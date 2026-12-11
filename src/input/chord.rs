//! Platform-independent hotkey state machine (see `docs/design.md`,
//! "Behaviour spec: hotkeys and HUD").
//!
//! This runs *inside* the low-level keyboard hook callback, so it must never
//! allocate, block, log or panic. All state lives in fixed-size arrays and
//! time is passed in by the caller (milliseconds, any monotonic origin).

use crate::input::keys::{KeyCode, SLOT_COUNT, Slot, is_modifier, normalize};

/// Max simultaneously tracked keys. Keyboards rarely report more than ~10.
pub const MAX_KEYS: usize = 16;
/// Recording a chord gives up after this long without completing (counted
/// from the start, or from the last new key).
pub const RECORD_TIMEOUT_MS: u64 = 10_000;
/// A chord being recorded is also done once its keys have been held this
/// long without a new key — so a lost key-up can't stall it.
pub const RECORD_SETTLE_MS: u64 = 2_000;
/// HUD search closes after this long without a key press.
pub const SEARCH_TIMEOUT_MS: u64 = 20_000;
/// The HUD's player-clip feed closes after this long without a key press.
pub const FEED_TIMEOUT_MS: u64 = 20_000;
/// Longest search query (characters).
pub const MAX_QUERY: usize = 24;

/// The HUD search text: a small, allocation-free string.
#[derive(Clone, Copy, Debug, Default)]
pub struct Query {
    chars: [char; MAX_QUERY],
    len: usize,
}

impl PartialEq for Query {
    fn eq(&self, other: &Self) -> bool {
        self.chars[..self.len] == other.chars[..other.len]
    }
}
impl Eq for Query {}

impl Query {
    pub fn push(&mut self, c: char) -> bool {
        if self.len == MAX_QUERY {
            return false;
        }
        self.chars[self.len] = c;
        self.len += 1;
        true
    }

    pub fn pop(&mut self) -> bool {
        if self.len == 0 {
            return false;
        }
        self.len -= 1;
        self.chars[self.len] = '\0';
        true
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Allocates; for the controller/UI, never inside the hook callback.
    pub fn as_string(&self) -> String {
        self.chars[..self.len].iter().collect()
    }
}

/// Text a key types into the HUD search on a US layout. The Windows hook
/// passes the active layout's character instead; this is the fallback.
/// Allocation-free (it can run inside the hook callback).
pub fn default_text(key: KeyCode) -> Option<char> {
    use KeyCode::*;
    const TABLE: [(KeyCode, char); 50] = [
        (KeyA, 'a'),
        (KeyB, 'b'),
        (KeyC, 'c'),
        (KeyD, 'd'),
        (KeyE, 'e'),
        (KeyF, 'f'),
        (KeyG, 'g'),
        (KeyH, 'h'),
        (KeyI, 'i'),
        (KeyJ, 'j'),
        (KeyK, 'k'),
        (KeyL, 'l'),
        (KeyM, 'm'),
        (KeyN, 'n'),
        (KeyO, 'o'),
        (KeyP, 'p'),
        (KeyQ, 'q'),
        (KeyR, 'r'),
        (KeyS, 's'),
        (KeyT, 't'),
        (KeyU, 'u'),
        (KeyV, 'v'),
        (KeyW, 'w'),
        (KeyX, 'x'),
        (KeyY, 'y'),
        (KeyZ, 'z'),
        (Digit0, '0'),
        (Digit1, '1'),
        (Digit2, '2'),
        (Digit3, '3'),
        (Digit4, '4'),
        (Digit5, '5'),
        (Digit6, '6'),
        (Digit7, '7'),
        (Digit8, '8'),
        (Digit9, '9'),
        (Numpad0, '0'),
        (Numpad1, '1'),
        (Numpad2, '2'),
        (Numpad3, '3'),
        (Numpad4, '4'),
        (Numpad5, '5'),
        (Numpad6, '6'),
        (Numpad7, '7'),
        (Numpad8, '8'),
        (Numpad9, '9'),
        (Space, ' '),
        (Minus, '-'),
        (Quote, '\''),
        (Period, '.'),
    ];
    TABLE.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
}

/// A small, allocation-free set of (normalized) keys.
#[derive(Clone, Copy, Debug)]
pub struct KeySet {
    keys: [Option<KeyCode>; MAX_KEYS],
    len: usize,
}

impl Default for KeySet {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl PartialEq for KeySet {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.is_subset_of(other)
    }
}
impl Eq for KeySet {}

impl KeySet {
    pub const EMPTY: KeySet = KeySet { keys: [None; MAX_KEYS], len: 0 };

    /// Builds a set from keys, normalizing left/right modifiers.
    pub fn from_keys(keys: &[KeyCode]) -> Self {
        let mut set = Self::EMPTY;
        for &k in keys {
            set.insert(normalize(k));
        }
        set
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.keys[..self.len].iter().filter_map(|k| *k)
    }

    pub fn contains(&self, key: KeyCode) -> bool {
        self.iter().any(|k| k == key)
    }

    /// Returns false if already present or the set is full.
    pub fn insert(&mut self, key: KeyCode) -> bool {
        if self.contains(key) || self.len == MAX_KEYS {
            return false;
        }
        self.keys[self.len] = Some(key);
        self.len += 1;
        true
    }

    pub fn remove(&mut self, key: KeyCode) -> bool {
        let Some(idx) = self.keys[..self.len].iter().position(|k| *k == Some(key)) else {
            return false;
        };
        self.keys[idx] = self.keys[self.len - 1];
        self.keys[self.len - 1] = None;
        self.len -= 1;
        true
    }

    pub fn clear(&mut self) {
        *self = Self::EMPTY;
    }

    pub fn is_subset_of(&self, other: &KeySet) -> bool {
        self.iter().all(|k| other.contains(k))
    }

    /// If `self` is exactly `base` plus one more key, returns that key.
    fn single_extra_over(&self, base: &KeySet) -> Option<KeyCode> {
        if self.len != base.len + 1 || !base.is_subset_of(self) {
            return None;
        }
        self.iter().find(|&k| !base.contains(k))
    }

    /// Allocates; for UI/config use only, never in the hook.
    pub fn to_vec(&self) -> Vec<KeyCode> {
        self.iter().collect()
    }
}

/// Machine settings, derived from the user's config and board.
#[derive(Clone, Copy, Debug)]
pub struct MachineConfig {
    pub enabled: bool,
    pub trigger: KeySet,
    /// Global "stop all sounds" chord (empty = off).
    pub stop: KeySet,
    /// Which slots currently have a clip bound.
    pub bound: [bool; SLOT_COUNT],
    pub hud_delay_ms: u64,
    pub timeout_ms: u64,
    pub keep_open: bool,
    /// Player clips are on: Tab on the HUD opens the feed.
    pub feed: bool,
}

impl Default for MachineConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger: KeySet::from_keys(&[KeyCode::ControlLeft, KeyCode::AltLeft, KeyCode::KeyS]),
            stop: KeySet::from_keys(&[KeyCode::ControlLeft, KeyCode::AltLeft, KeyCode::KeyX]),
            bound: [false; SLOT_COUNT],
            hud_delay_ms: 120,
            timeout_ms: 4_000,
            keep_open: false,
            feed: false,
        }
    }
}

impl MachineConfig {
    fn is_bound(&self, slot: Slot) -> bool {
        self.bound[slot.index()]
    }

    /// `key` just completed the stop chord.
    fn completes_stop(&self, key: KeyCode, held: &KeySet) -> bool {
        !self.stop.is_empty() && self.stop.contains(key) && *held == self.stop
    }
}

/// Side effects requested by the machine; executed by the hook thread's
/// message loop *after* the hook callback has returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The trigger chord fired; the HUD is armed but not yet visible.
    Armed,
    /// The show delay elapsed while still armed: draw the HUD.
    ShowHud,
    /// Leave the armed state (hide the HUD if it is visible).
    Disarmed,
    Play(Slot),
    StopAll,
    /// Chord recording finished with these keys.
    Recorded(KeySet),
    /// The keys recorded so far (live feedback while recording a chord).
    RecordProgress(KeySet),
    /// Recording was cancelled (Esc or the UI's Cancel).
    RecordCancelled,
    /// No key arrived before [`RECORD_TIMEOUT_MS`].
    RecordTimedOut,
    /// Enter was pressed on the HUD: switch it to library search.
    SearchStart,
    /// The search text changed.
    SearchQuery(Query),
    /// Move the selection by this many rows.
    SearchMove(i8),
    /// Play the selected search result.
    SearchConfirm,
    /// Tab was pressed on the HUD: show the player-clip feed.
    FeedOpen,
    /// Move the feed selection by this many rows.
    FeedMove(i8),
    /// Hear the selected bite (monitor only).
    FeedPreview,
    /// Save the selected bite to the library, bound to this key if any.
    FeedSave(Option<Slot>),
    /// Remove the selected bite from the feed.
    FeedDismiss,
}

/// How a recording finishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordMode {
    /// A combination: finishes when all its keys are released.
    Chord,
    /// One key: finishes as soon as it is pressed (push-to-talk).
    SingleKey,
}

/// Fixed-capacity list of actions produced by a single event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Actions {
    items: [Option<Action>; 4],
    len: usize,
}

impl Actions {
    fn push(&mut self, action: Action) {
        if self.len < self.items.len() {
            self.items[self.len] = Some(action);
            self.len += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = Action> + '_ {
        self.items[..self.len].iter().filter_map(|a| *a)
    }
}

/// What the hook should do with one key event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// Block the event from reaching other applications.
    pub swallow: bool,
    pub actions: Actions,
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Idle,
    Armed {
        armed_at: u64,
        deadline: u64,
        shown: bool,
        /// Keys already held when the HUD armed; they don't count as slot
        /// presses until released and pressed again.
        ignore: KeySet,
    },
    Recording {
        started: u64,
        peak: KeySet,
        mode: RecordMode,
        /// When the last new key joined `peak`.
        changed: u64,
    },
    /// The HUD shows library search; every key press is captured.
    Search {
        deadline: u64,
        query: Query,
    },
    /// The HUD shows the player-clip feed; every key press is captured.
    Feed {
        deadline: u64,
    },
}

pub struct HotkeyMachine {
    cfg: MachineConfig,
    held: KeySet,
    swallowed: KeySet,
    phase: Phase,
}

impl HotkeyMachine {
    pub fn new(cfg: MachineConfig) -> Self {
        Self { cfg, held: KeySet::EMPTY, swallowed: KeySet::EMPTY, phase: Phase::Idle }
    }

    pub fn config(&self) -> &MachineConfig {
        &self.cfg
    }

    /// Replace the config. Disarms if hotkeys were just disabled.
    pub fn set_config(&mut self, cfg: MachineConfig) -> Actions {
        self.cfg = cfg;
        let mut actions = Actions::default();
        if !cfg.enabled && self.is_armed() {
            self.disarm(&mut actions);
        }
        actions
    }

    /// The HUD is open (key grid, search or feed).
    pub fn is_armed(&self) -> bool {
        matches!(self.phase, Phase::Armed { .. } | Phase::Search { .. } | Phase::Feed { .. })
    }

    pub fn is_in_feed(&self) -> bool {
        matches!(self.phase, Phase::Feed { .. })
    }

    pub fn is_searching(&self) -> bool {
        matches!(self.phase, Phase::Search { .. })
    }

    pub fn is_recording(&self) -> bool {
        matches!(self.phase, Phase::Recording { .. })
    }

    /// True while the caller should call [`tick`](Self::tick) periodically.
    pub fn needs_tick(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    pub fn held(&self) -> &KeySet {
        &self.held
    }

    /// Start capturing the next chord/key (all keys are swallowed meanwhile).
    pub fn start_recording(&mut self, now: u64, mode: RecordMode) -> Actions {
        let mut actions = Actions::default();
        if self.is_armed() {
            self.disarm(&mut actions);
        }
        // Start from a clean slate: a key whose key-up we missed must not
        // keep the recording from ever finishing.
        self.held.clear();
        self.swallowed.clear();
        self.phase = Phase::Recording { started: now, peak: KeySet::EMPTY, mode, changed: now };
        actions
    }

    /// While idle, forget keys we swallowed: if no key event has arrived for
    /// a while, their key-ups were lost (we can't ask the OS about them,
    /// because swallowed presses never reach its key state).
    pub fn forget_swallowed(&mut self) {
        if !matches!(self.phase, Phase::Idle) {
            return;
        }
        let swallowed = self.swallowed;
        for key in swallowed.iter() {
            self.held.remove(key);
        }
        self.swallowed.clear();
    }

    pub fn cancel_recording(&mut self) -> Actions {
        let mut actions = Actions::default();
        if self.is_recording() {
            self.phase = Phase::Idle;
            actions.push(Action::RecordCancelled);
        }
        actions
    }

    /// Forget all held keys (e.g. after session lock/unlock) and disarm.
    pub fn reset(&mut self) -> Actions {
        let mut actions = Actions::default();
        self.held.clear();
        self.swallowed.clear();
        match self.phase {
            Phase::Armed { .. } | Phase::Search { .. } | Phase::Feed { .. } => self.disarm(&mut actions),
            Phase::Recording { .. } => {
                self.phase = Phase::Idle;
                actions.push(Action::RecordCancelled);
            }
            Phase::Idle => {}
        }
        actions
    }

    /// Drop held keys whose key-up we missed. `still_down` is queried for
    /// each held key (normalized form) that we did *not* swallow: swallowed
    /// keys never reach the OS key state, so they can't be checked that way.
    pub fn release_stale(&mut self, mut still_down: impl FnMut(KeyCode) -> bool) {
        let mut i = 0;
        while i < self.held.len() {
            let key = self.held.keys[i].expect("held keys are dense");
            if self.swallowed.contains(key) || still_down(key) {
                i += 1;
            } else {
                self.held.remove(key);
                self.swallowed.remove(key);
                if let Phase::Armed { ignore, .. } = &mut self.phase {
                    ignore.remove(key);
                }
            }
        }
    }

    /// Feed one key event. `down` is false for key-up. Search text uses
    /// [`default_text`]; see [`on_key_text`](Self::on_key_text).
    pub fn on_key(&mut self, raw: KeyCode, down: bool, now: u64) -> Decision {
        self.on_key_text(raw, down, now, default_text(raw))
    }

    /// Like [`on_key`](Self::on_key), with the character this key types in
    /// the user's keyboard layout (for HUD search).
    pub fn on_key_text(&mut self, raw: KeyCode, down: bool, now: u64, text: Option<char>) -> Decision {
        let key = normalize(raw);
        if down { self.on_key_down(key, now, text) } else { self.on_key_up(key) }
    }

    fn on_key_down(&mut self, key: KeyCode, now: u64, text: Option<char>) -> Decision {
        let mut d = Decision::default();
        let is_repeat = !self.held.insert(key) && self.held.contains(key);
        // While searching, holding Backspace/arrows repeats; in the feed,
        // arrows do. Nothing else does.
        let repeats = (self.is_searching() && matches!(key, KeyCode::Backspace | KeyCode::ArrowUp | KeyCode::ArrowDown))
            || (self.is_in_feed() && matches!(key, KeyCode::ArrowUp | KeyCode::ArrowDown));
        if is_repeat && !repeats {
            // Auto-repeat: mirror whatever we did with the original press.
            d.swallow = self.swallowed.contains(key);
            return d;
        }

        match self.phase {
            Phase::Search { mut query, .. } => {
                // Everything typed while searching belongs to the HUD.
                self.swallow(key, &mut d);
                let deadline = now + SEARCH_TIMEOUT_MS;
                match key {
                    KeyCode::Escape => self.disarm(&mut d.actions),
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        d.actions.push(Action::SearchConfirm);
                        self.disarm(&mut d.actions);
                    }
                    _ if self.cfg.completes_stop(key, &self.held) => {
                        d.actions.push(Action::StopAll);
                        self.disarm(&mut d.actions);
                    }
                    KeyCode::ArrowUp => {
                        d.actions.push(Action::SearchMove(-1));
                        self.phase = Phase::Search { deadline, query };
                    }
                    KeyCode::ArrowDown => {
                        d.actions.push(Action::SearchMove(1));
                        self.phase = Phase::Search { deadline, query };
                    }
                    KeyCode::Backspace => {
                        if query.pop() {
                            d.actions.push(Action::SearchQuery(query));
                        }
                        self.phase = Phase::Search { deadline, query };
                    }
                    _ => {
                        if let Some(c) = text
                            && query.push(c)
                        {
                            d.actions.push(Action::SearchQuery(query));
                        }
                        self.phase = Phase::Search { deadline, query };
                    }
                }
            }

            Phase::Feed { .. } => {
                // The feed is a modal list: every key belongs to the HUD.
                self.swallow(key, &mut d);
                let deadline = now + FEED_TIMEOUT_MS;
                self.phase = Phase::Feed { deadline };
                match key {
                    KeyCode::Escape => self.disarm(&mut d.actions),
                    _ if self.cfg.completes_stop(key, &self.held) => {
                        d.actions.push(Action::StopAll);
                        self.disarm(&mut d.actions);
                    }
                    KeyCode::ArrowUp => d.actions.push(Action::FeedMove(-1)),
                    KeyCode::ArrowDown => d.actions.push(Action::FeedMove(1)),
                    KeyCode::Space => d.actions.push(Action::FeedPreview),
                    KeyCode::Delete | KeyCode::Backspace => d.actions.push(Action::FeedDismiss),
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        d.actions.push(Action::FeedSave(None));
                        self.disarm(&mut d.actions);
                    }
                    KeyCode::Tab => {
                        // Back to the key grid.
                        self.phase = Phase::Armed { armed_at: now, deadline: now + self.cfg.timeout_ms, shown: true, ignore: self.held };
                        d.actions.push(Action::ShowHud);
                    }
                    _ => {
                        if let Some(slot) = Slot::from_key(key) {
                            d.actions.push(Action::FeedSave(Some(slot)));
                            self.disarm(&mut d.actions);
                        }
                    }
                }
            }

            Phase::Recording { started, mut peak, mode, changed } => {
                self.swallow(key, &mut d);
                if key == KeyCode::Escape && peak.is_empty() {
                    self.phase = Phase::Idle;
                    d.actions.push(Action::RecordCancelled);
                } else if mode == RecordMode::SingleKey {
                    self.phase = Phase::Idle;
                    d.actions.push(Action::Recorded(KeySet::from_keys(&[key])));
                } else {
                    let changed = if peak.insert(key) {
                        d.actions.push(Action::RecordProgress(peak));
                        now
                    } else {
                        changed
                    };
                    self.phase = Phase::Recording { started, peak, mode, changed };
                }
            }

            Phase::Idle => {
                if !self.cfg.enabled {
                    return d;
                }
                if self.cfg.completes_stop(key, &self.held) {
                    self.swallow(key, &mut d);
                    d.actions.push(Action::StopAll);
                    return d;
                }
                let trigger = self.cfg.trigger;
                if trigger.is_empty() || !trigger.contains(key) {
                    return d;
                }
                if self.held == trigger {
                    self.swallow(key, &mut d);
                    self.arm(now, &mut d.actions);
                } else if let Some(extra) = self.held.single_extra_over(&trigger)
                    && let Some(slot) = Slot::from_key(extra)
                    && self.cfg.is_bound(slot)
                {
                    // Slot key was already down when the chord completed.
                    self.swallow(key, &mut d);
                    d.actions.push(Action::Play(slot));
                }
            }

            Phase::Armed { armed_at, shown, ignore, .. } => {
                if key == KeyCode::Escape {
                    self.swallow(key, &mut d);
                    self.disarm(&mut d.actions);
                } else if key == KeyCode::Backspace {
                    self.swallow(key, &mut d);
                    d.actions.push(Action::StopAll);
                    self.after_use(now, armed_at, shown, ignore, &mut d.actions);
                } else if self.cfg.completes_stop(key, &self.held) {
                    self.swallow(key, &mut d);
                    d.actions.push(Action::StopAll);
                    self.disarm(&mut d.actions);
                } else if matches!(key, KeyCode::Enter | KeyCode::NumpadEnter) {
                    self.swallow(key, &mut d);
                    self.phase = Phase::Search { deadline: now + SEARCH_TIMEOUT_MS, query: Query::default() };
                    d.actions.push(Action::SearchStart);
                } else if key == KeyCode::Tab && self.cfg.feed {
                    self.swallow(key, &mut d);
                    self.phase = Phase::Feed { deadline: now + FEED_TIMEOUT_MS };
                    d.actions.push(Action::FeedOpen);
                } else if let Some(slot) = Slot::from_key(key)
                    && self.cfg.is_bound(slot)
                    && !ignore.contains(key)
                {
                    self.swallow(key, &mut d);
                    d.actions.push(Action::Play(slot));
                    self.after_use(now, armed_at, shown, ignore, &mut d.actions);
                } else if self.held == self.cfg.trigger && self.cfg.trigger.contains(key) {
                    // Pressing the chord again toggles the HUD off.
                    self.swallow(key, &mut d);
                    self.disarm(&mut d.actions);
                }
                // Anything else passes through to the game.
            }
        }
        d
    }

    fn on_key_up(&mut self, key: KeyCode) -> Decision {
        let mut d = Decision::default();
        self.held.remove(key);
        if let Phase::Armed { ignore, .. } = &mut self.phase {
            ignore.remove(key);
        }
        d.swallow = self.swallowed.remove(key);
        // Done once every recorded key is up (other held keys don't matter).
        if let Phase::Recording { peak, .. } = self.phase
            && !peak.is_empty()
            && peak.iter().all(|k| !self.held.contains(k))
        {
            self.phase = Phase::Idle;
            d.actions.push(Action::Recorded(peak));
        }
        d
    }

    /// Advance timers. Call every ~15–30 ms while [`needs_tick`](Self::needs_tick).
    pub fn tick(&mut self, now: u64) -> Actions {
        let mut actions = Actions::default();
        match self.phase {
            Phase::Armed { armed_at, deadline, shown, ignore } => {
                if now >= deadline {
                    self.disarm(&mut actions);
                } else if !shown && now >= armed_at + self.cfg.hud_delay_ms {
                    self.phase = Phase::Armed { armed_at, deadline, shown: true, ignore };
                    actions.push(Action::ShowHud);
                }
            }
            Phase::Recording { started, peak, changed, .. } => {
                let settled = peak.iter().any(|k| !is_modifier(k)) && now >= changed + RECORD_SETTLE_MS;
                if settled {
                    self.phase = Phase::Idle;
                    actions.push(Action::Recorded(peak));
                } else if now >= started.max(changed) + RECORD_TIMEOUT_MS {
                    self.phase = Phase::Idle;
                    actions.push(Action::RecordTimedOut);
                }
            }
            Phase::Search { deadline, .. } | Phase::Feed { deadline } => {
                if now >= deadline {
                    self.disarm(&mut actions);
                }
            }
            Phase::Idle => {}
        }
        actions
    }

    fn swallow(&mut self, key: KeyCode, d: &mut Decision) {
        d.swallow = true;
        self.swallowed.insert(key);
    }

    fn arm(&mut self, now: u64, actions: &mut Actions) {
        let shown = self.cfg.hud_delay_ms == 0;
        self.phase = Phase::Armed { armed_at: now, deadline: now + self.cfg.timeout_ms, shown, ignore: self.held };
        actions.push(Action::Armed);
        if shown {
            actions.push(Action::ShowHud);
        }
    }

    /// After a play/stop: close the HUD, or keep it open and extend the timeout.
    fn after_use(&mut self, now: u64, armed_at: u64, shown: bool, ignore: KeySet, actions: &mut Actions) {
        if self.cfg.keep_open {
            self.phase = Phase::Armed { armed_at, deadline: now + self.cfg.timeout_ms, shown, ignore };
        } else {
            self.disarm(actions);
        }
    }

    fn disarm(&mut self, actions: &mut Actions) {
        self.phase = Phase::Idle;
        actions.push(Action::Disarmed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    fn slot(k: KeyCode) -> Slot {
        Slot::from_key(k).unwrap()
    }

    fn machine_with(bound: &[KeyCode], f: impl FnOnce(&mut MachineConfig)) -> HotkeyMachine {
        let mut cfg = MachineConfig::default();
        for &k in bound {
            cfg.bound[slot(k).index()] = true;
        }
        f(&mut cfg);
        HotkeyMachine::new(cfg)
    }

    fn machine(bound: &[KeyCode]) -> HotkeyMachine {
        machine_with(bound, |_| {})
    }

    /// Feed (key, down) at time `t`; returns (swallowed, actions).
    fn press(m: &mut HotkeyMachine, key: KeyCode, down: bool, t: u64) -> (bool, Vec<Action>) {
        let d = m.on_key(key, down, t);
        (d.swallow, d.actions.iter().collect())
    }

    fn down(m: &mut HotkeyMachine, key: KeyCode, t: u64) -> (bool, Vec<Action>) {
        press(m, key, true, t)
    }

    fn up(m: &mut HotkeyMachine, key: KeyCode, t: u64) -> (bool, Vec<Action>) {
        press(m, key, false, t)
    }

    fn tick(m: &mut HotkeyMachine, t: u64) -> Vec<Action> {
        m.tick(t).iter().collect()
    }

    /// Press Ctrl+Alt+S (the default trigger) at time t.
    fn arm(m: &mut HotkeyMachine, t: u64) {
        assert_eq!(down(m, ControlLeft, t), (false, vec![]));
        assert_eq!(down(m, AltLeft, t), (false, vec![]));
        assert_eq!(down(m, KeyS, t), (true, vec![Action::Armed]));
    }

    fn release_trigger(m: &mut HotkeyMachine, t: u64) {
        assert_eq!(up(m, KeyS, t), (true, vec![]));
        assert_eq!(up(m, AltLeft, t), (false, vec![]));
        assert_eq!(up(m, ControlLeft, t), (false, vec![]));
    }

    #[test]
    fn exact_chord_arms_and_swallows_only_the_completing_key() {
        let mut m = machine(&[Digit1]);
        arm(&mut m, 0);
        assert!(m.is_armed());
        release_trigger(&mut m, 10);
        assert!(m.is_armed());
    }

    #[test]
    fn superset_of_chord_does_not_arm() {
        let mut m = machine(&[Digit1]);
        down(&mut m, ControlLeft, 0);
        down(&mut m, ShiftLeft, 0);
        down(&mut m, AltLeft, 0);
        assert_eq!(down(&mut m, KeyS, 0), (false, vec![]));
        assert!(!m.is_armed());
    }

    #[test]
    fn either_side_modifier_matches() {
        let mut m = machine(&[]);
        down(&mut m, ControlRight, 0);
        down(&mut m, AltLeft, 0);
        assert_eq!(down(&mut m, KeyS, 0), (true, vec![Action::Armed]));
        // Releasing the right-hand key releases the normalized key.
        up(&mut m, KeyS, 1);
        up(&mut m, ControlRight, 1);
        assert!(!m.held().contains(ControlLeft));
    }

    #[test]
    fn non_trigger_keys_pass_through_when_idle() {
        let mut m = machine(&[KeyW]);
        assert_eq!(down(&mut m, KeyW, 0), (false, vec![]));
        assert_eq!(up(&mut m, KeyW, 0), (false, vec![]));
    }

    #[test]
    fn hud_is_shown_only_after_the_delay() {
        let mut m = machine(&[]);
        arm(&mut m, 1000);
        assert_eq!(tick(&mut m, 1050), vec![]);
        assert_eq!(tick(&mut m, 1120), vec![Action::ShowHud]);
        assert_eq!(tick(&mut m, 1150), vec![]);
    }

    #[test]
    fn zero_delay_shows_hud_immediately() {
        let mut m = machine_with(&[], |c| c.hud_delay_ms = 0);
        down(&mut m, ControlLeft, 0);
        down(&mut m, AltLeft, 0);
        assert_eq!(down(&mut m, KeyS, 0), (true, vec![Action::Armed, Action::ShowHud]));
    }

    #[test]
    fn bound_slot_plays_disarms_and_swallows_its_key_up() {
        let mut m = machine(&[Digit1]);
        arm(&mut m, 0);
        release_trigger(&mut m, 10);
        assert_eq!(tick(&mut m, 200), vec![Action::ShowHud]);
        assert_eq!(down(&mut m, Digit1, 500), (true, vec![Action::Play(slot(Digit1)), Action::Disarmed]));
        assert!(!m.is_armed());
        assert_eq!(up(&mut m, Digit1, 600), (true, vec![]));
    }

    #[test]
    fn unbound_slot_passes_through_and_keeps_hud() {
        let mut m = machine(&[Digit1]);
        arm(&mut m, 0);
        release_trigger(&mut m, 10);
        assert_eq!(down(&mut m, KeyW, 20), (false, vec![]));
        assert_eq!(up(&mut m, KeyW, 30), (false, vec![]));
        assert!(m.is_armed());
    }

    #[test]
    fn escape_cancels_and_is_swallowed() {
        let mut m = machine(&[Digit1]);
        arm(&mut m, 0);
        release_trigger(&mut m, 10);
        assert_eq!(down(&mut m, Escape, 20), (true, vec![Action::Disarmed]));
        assert_eq!(up(&mut m, Escape, 30), (true, vec![]));
        // Escape while idle is untouched.
        assert_eq!(down(&mut m, Escape, 40), (false, vec![]));
    }

    #[test]
    fn backspace_stops_all() {
        let mut m = machine(&[]);
        arm(&mut m, 0);
        release_trigger(&mut m, 10);
        assert_eq!(down(&mut m, Backspace, 20), (true, vec![Action::StopAll, Action::Disarmed]));
        assert_eq!(up(&mut m, Backspace, 30), (true, vec![]));
    }

    #[test]
    fn direct_play_with_chord_still_held_never_shows_hud() {
        let mut m = machine(&[Digit1]);
        arm(&mut m, 0);
        assert_eq!(down(&mut m, Digit1, 40), (true, vec![Action::Play(slot(Digit1)), Action::Disarmed]));
        assert_eq!(tick(&mut m, 500), vec![]);
    }

    #[test]
    fn direct_play_with_slot_key_pressed_first() {
        let mut m = machine(&[Digit1]);
        assert_eq!(down(&mut m, Digit1, 0), (false, vec![]));
        down(&mut m, ControlLeft, 1);
        down(&mut m, AltLeft, 2);
        assert_eq!(down(&mut m, KeyS, 3), (true, vec![Action::Play(slot(Digit1))]));
        assert!(!m.is_armed());
        // Unbound extra key does nothing.
        let mut m = machine(&[]);
        down(&mut m, Digit1, 0);
        down(&mut m, ControlLeft, 1);
        down(&mut m, AltLeft, 2);
        assert_eq!(down(&mut m, KeyS, 3), (false, vec![]));
    }

    #[test]
    fn keys_held_when_arming_need_a_fresh_press() {
        // S is both the chord's last key and a bound slot.
        let mut m = machine(&[KeyS]);
        arm(&mut m, 0);
        // Auto-repeat of the held S is swallowed but does not play.
        assert_eq!(down(&mut m, KeyS, 30), (true, vec![]));
        assert_eq!(up(&mut m, KeyS, 40), (true, vec![]));
        // A fresh press plays it (slot wins over re-triggering).
        assert_eq!(down(&mut m, KeyS, 50), (true, vec![Action::Play(slot(KeyS)), Action::Disarmed]));
    }

    #[test]
    fn auto_repeat_of_passed_keys_keeps_passing() {
        let mut m = machine(&[]);
        arm(&mut m, 0);
        release_trigger(&mut m, 1);
        assert_eq!(down(&mut m, KeyW, 2), (false, vec![]));
        assert_eq!(down(&mut m, KeyW, 3), (false, vec![]));
        assert!(m.is_armed());
    }

    #[test]
    fn timeout_disarms() {
        let mut m = machine(&[]);
        arm(&mut m, 0);
        assert_eq!(tick(&mut m, 3_999), vec![Action::ShowHud]);
        assert_eq!(tick(&mut m, 4_000), vec![Action::Disarmed]);
        assert!(!m.needs_tick());
    }

    #[test]
    fn keep_open_plays_repeatedly_and_extends_timeout() {
        let mut m = machine_with(&[Digit1, Digit2], |c| c.keep_open = true);
        arm(&mut m, 0);
        release_trigger(&mut m, 1);
        assert_eq!(down(&mut m, Digit1, 3_000), (true, vec![Action::Play(slot(Digit1))]));
        up(&mut m, Digit1, 3_010);
        assert_eq!(down(&mut m, Digit2, 3_500), (true, vec![Action::Play(slot(Digit2))]));
        assert!(m.is_armed());
        assert_eq!(tick(&mut m, 5_000), vec![Action::ShowHud]);
        assert_eq!(tick(&mut m, 7_500), vec![Action::Disarmed]);
    }

    #[test]
    fn pressing_the_chord_again_toggles_off() {
        let mut m = machine_with(&[], |c| {
            c.trigger = KeySet::from_keys(&[PageUp, PageDown, ArrowUp]);
        });
        down(&mut m, PageUp, 0);
        down(&mut m, PageDown, 0);
        assert_eq!(down(&mut m, ArrowUp, 0), (true, vec![Action::Armed]));
        assert_eq!(up(&mut m, ArrowUp, 10), (true, vec![]));
        assert_eq!(down(&mut m, ArrowUp, 20), (true, vec![Action::Disarmed]));
    }

    #[test]
    fn disabled_machine_ignores_trigger() {
        let mut m = machine_with(&[], |c| c.enabled = false);
        down(&mut m, ControlLeft, 0);
        down(&mut m, AltLeft, 0);
        assert_eq!(down(&mut m, KeyS, 0), (false, vec![]));
    }

    #[test]
    fn disabling_while_armed_disarms() {
        let mut m = machine(&[]);
        arm(&mut m, 0);
        let mut cfg = *m.config();
        cfg.enabled = false;
        assert_eq!(m.set_config(cfg).iter().collect::<Vec<_>>(), vec![Action::Disarmed]);
    }

    #[test]
    fn recording_captures_the_peak_chord_and_swallows_everything() {
        let mut m = machine(&[]);
        m.start_recording(0, RecordMode::Chord);
        let progress = |keys: &[KeyCode]| vec![Action::RecordProgress(KeySet::from_keys(keys))];
        assert_eq!(down(&mut m, ControlRight, 1), (true, progress(&[ControlLeft])));
        assert_eq!(down(&mut m, ShiftLeft, 2), (true, progress(&[ControlLeft, ShiftLeft])));
        assert_eq!(down(&mut m, KeyF, 3), (true, progress(&[ControlLeft, ShiftLeft, KeyF])));
        assert_eq!(up(&mut m, KeyF, 4), (true, vec![]));
        assert_eq!(up(&mut m, ShiftLeft, 5), (true, vec![]));
        let (sw, actions) = up(&mut m, ControlRight, 6);
        assert!(sw);
        assert_eq!(actions, vec![Action::Recorded(KeySet::from_keys(&[ControlLeft, ShiftLeft, KeyF]))]);
        assert!(!m.is_recording());
    }

    #[test]
    fn recording_is_cancelled_by_escape_or_timeout() {
        let mut m = machine(&[]);
        m.start_recording(0, RecordMode::Chord);
        assert_eq!(down(&mut m, Escape, 1), (true, vec![Action::RecordCancelled]));
        assert_eq!(up(&mut m, Escape, 2), (true, vec![]));

        m.start_recording(100, RecordMode::SingleKey);
        assert_eq!(tick(&mut m, 100 + RECORD_TIMEOUT_MS), vec![Action::RecordTimedOut]);
    }

    #[test]
    fn a_held_chord_finishes_after_settling_even_if_key_ups_are_lost() {
        let mut m = machine(&[]);
        m.start_recording(0, RecordMode::Chord);
        down(&mut m, ControlLeft, 100);
        down(&mut m, AltLeft, 200);
        // Only modifiers so far: never settles, however long it's held.
        assert_eq!(tick(&mut m, 200 + RECORD_SETTLE_MS + 500), vec![]);
        down(&mut m, KeyS, 3_000);
        assert_eq!(tick(&mut m, 3_000 + RECORD_SETTLE_MS - 1), vec![]);
        assert_eq!(tick(&mut m, 3_000 + RECORD_SETTLE_MS), vec![Action::Recorded(KeySet::from_keys(&[ControlLeft, AltLeft, KeyS]))]);
        assert!(!m.is_recording());
        // The late key-ups are still swallowed (their presses were).
        assert_eq!(up(&mut m, KeyS, 6_000), (true, vec![]));
    }

    #[test]
    fn the_recording_timeout_restarts_with_each_new_key() {
        let mut m = machine(&[]);
        m.start_recording(0, RecordMode::Chord);
        down(&mut m, ControlLeft, 9_000);
        assert_eq!(tick(&mut m, RECORD_TIMEOUT_MS + 100), vec![], "a key arrived at 9 s");
        assert_eq!(tick(&mut m, 9_000 + RECORD_TIMEOUT_MS), vec![Action::RecordTimedOut]);
    }

    #[test]
    fn single_key_recording_finishes_on_the_first_press() {
        let mut m = machine(&[]);
        m.start_recording(0, RecordMode::SingleKey);
        assert_eq!(down(&mut m, KeyV, 1), (true, vec![Action::Recorded(KeySet::from_keys(&[KeyV]))]));
        assert!(!m.is_recording());
        // Its key-up is swallowed too, so nothing half-typed reaches apps.
        assert_eq!(up(&mut m, KeyV, 2), (true, vec![]));
        // A modifier on its own is a valid push-to-talk key.
        m.start_recording(10, RecordMode::SingleKey);
        assert_eq!(down(&mut m, AltLeft, 11), (true, vec![Action::Recorded(KeySet::from_keys(&[AltLeft]))]));
        // Esc still cancels.
        m.start_recording(20, RecordMode::SingleKey);
        assert_eq!(down(&mut m, Escape, 21), (true, vec![Action::RecordCancelled]));
    }

    #[test]
    fn stale_keys_do_not_block_recording() {
        let mut m = machine(&[]);
        // Key-ups that never arrived (e.g. focus moved to a protected window).
        down(&mut m, ShiftLeft, 0);
        down(&mut m, ControlLeft, 0);
        down(&mut m, AltLeft, 0);
        down(&mut m, KeyS, 0); // swallowed: arms the HUD
        m.reset();
        down(&mut m, KeyQ, 1);
        m.start_recording(5, RecordMode::Chord);
        down(&mut m, KeyV, 6);
        assert_eq!(up(&mut m, KeyV, 7), (true, vec![Action::Recorded(KeySet::from_keys(&[KeyV]))]));
        // A key held from before recording started (Q) never joins the chord.
        assert_eq!(up(&mut m, KeyQ, 8), (false, vec![]));
    }

    #[test]
    fn recording_ignores_unrelated_keys_still_held() {
        let mut m = machine(&[]);
        m.start_recording(0, RecordMode::Chord);
        down(&mut m, ControlLeft, 1);
        down(&mut m, KeyF, 2);
        up(&mut m, KeyF, 3);
        // Ctrl is still down, so the chord isn't finished yet.
        assert!(m.is_recording());
        assert_eq!(up(&mut m, ControlLeft, 4), (true, vec![Action::Recorded(KeySet::from_keys(&[ControlLeft, KeyF]))]));
    }

    #[test]
    fn lost_key_ups_of_swallowed_keys_can_be_forgotten() {
        let mut m = machine(&[]);
        arm(&mut m, 0); // S swallowed
        m.tick(10_000); // HUD times out; S's key-up never arrives
        assert!(m.held().contains(KeyS));
        // Ctrl and Alt are released for real; S stays stuck.
        up(&mut m, ControlLeft, 10_001);
        up(&mut m, AltLeft, 10_002);
        assert_eq!(m.held().len(), 1);
        // Housekeeping after a quiet spell fixes it.
        m.forget_swallowed();
        assert!(m.held().is_empty());
        arm(&mut m, 20_000);
    }

    #[test]
    fn stale_held_keys_can_be_released() {
        let mut m = machine(&[]);
        // Shift's key-up was lost (e.g. during a UAC prompt).
        down(&mut m, ShiftLeft, 0);
        down(&mut m, ControlLeft, 1);
        down(&mut m, AltLeft, 2);
        assert_eq!(down(&mut m, KeyS, 3), (false, vec![]));
        up(&mut m, KeyS, 4);
        m.release_stale(|k| k != ShiftLeft);
        assert_eq!(down(&mut m, KeyS, 5), (true, vec![Action::Armed]));
    }

    #[test]
    fn swallowed_keys_are_not_released_as_stale() {
        let mut m = machine(&[Digit1]);
        arm(&mut m, 0);
        // The OS never saw S go down (we swallowed it), so it reports "up".
        m.release_stale(|_| false);
        assert!(m.held().contains(KeyS));
        assert!(!m.held().contains(ControlLeft));
        assert_eq!(up(&mut m, KeyS, 1), (true, vec![]));
    }

    #[test]
    fn reset_disarms_and_forgets_keys() {
        let mut m = machine(&[]);
        arm(&mut m, 0);
        assert_eq!(m.reset().iter().collect::<Vec<_>>(), vec![Action::Disarmed]);
        assert!(m.held().is_empty());
        // The swallowed S key-up is no longer swallowed after a reset.
        assert_eq!(up(&mut m, KeyS, 1), (false, vec![]));
    }

    #[test]
    fn stop_chord_stops_everything_when_idle() {
        let mut m = machine(&[KeyX]);
        assert_eq!(down(&mut m, ControlLeft, 0), (false, vec![]));
        assert_eq!(down(&mut m, AltRight, 0), (false, vec![]));
        assert_eq!(down(&mut m, KeyX, 0), (true, vec![Action::StopAll]));
        assert!(!m.is_armed());
        assert_eq!(up(&mut m, KeyX, 1), (true, vec![]));
    }

    #[test]
    fn stop_chord_while_armed_stops_and_closes_the_hud() {
        let mut m = machine(&[KeyX]);
        arm(&mut m, 0);
        assert_eq!(up(&mut m, KeyS, 10), (true, vec![]));
        // Ctrl+Alt still held; X completes the stop chord (it wins over slot X).
        assert_eq!(down(&mut m, KeyX, 20), (true, vec![Action::StopAll, Action::Disarmed]));
    }

    #[test]
    fn stop_chord_needs_an_exact_match_and_can_be_turned_off() {
        let mut m = machine(&[]);
        down(&mut m, ControlLeft, 0);
        down(&mut m, ShiftLeft, 0);
        down(&mut m, AltLeft, 0);
        assert_eq!(down(&mut m, KeyX, 0), (false, vec![]));

        let mut m = machine_with(&[], |c| c.stop = KeySet::EMPTY);
        down(&mut m, ControlLeft, 0);
        down(&mut m, AltLeft, 0);
        assert_eq!(down(&mut m, KeyX, 0), (false, vec![]));

        let mut m = machine_with(&[], |c| c.enabled = false);
        down(&mut m, ControlLeft, 0);
        down(&mut m, AltLeft, 0);
        assert_eq!(down(&mut m, KeyX, 0), (false, vec![]));
    }

    fn q(s: &str) -> Query {
        let mut q = Query::default();
        s.chars().for_each(|c| {
            q.push(c);
        });
        q
    }

    /// Arm the HUD, release the chord, press Enter: now searching.
    fn start_search(m: &mut HotkeyMachine, t: u64) {
        arm(m, t);
        release_trigger(m, t + 1);
        assert_eq!(down(m, Enter, t + 2), (true, vec![Action::SearchStart]));
        assert_eq!(up(m, Enter, t + 3), (true, vec![]));
        assert!(m.is_searching());
    }

    #[test]
    fn enter_on_the_hud_starts_search_and_typing_builds_the_query() {
        let mut m = machine(&[KeyB]);
        start_search(&mut m, 0);
        // Slot keys type instead of playing; everything is swallowed.
        assert_eq!(down(&mut m, KeyB, 10), (true, vec![Action::SearchQuery(q("b"))]));
        up(&mut m, KeyB, 11);
        assert_eq!(down(&mut m, KeyR, 12), (true, vec![Action::SearchQuery(q("br"))]));
        up(&mut m, KeyR, 13);
        assert_eq!(down(&mut m, Space, 14), (true, vec![Action::SearchQuery(q("br "))]));
        up(&mut m, Space, 15);
        // Modifiers are captured but type nothing.
        assert_eq!(down(&mut m, ShiftLeft, 16), (true, vec![]));
        assert_eq!(up(&mut m, ShiftLeft, 17), (true, vec![]));
        assert_eq!(q("br ").as_string(), "br ");
    }

    /// Arm the HUD, release the chord, press Tab: now in the feed.
    fn open_feed(m: &mut HotkeyMachine, t: u64) {
        arm(m, t);
        release_trigger(m, t + 1);
        assert_eq!(down(m, Tab, t + 2), (true, vec![Action::FeedOpen]));
        assert_eq!(up(m, Tab, t + 3), (true, vec![]));
        assert!(m.is_in_feed() && m.is_armed());
    }

    fn feed_machine() -> HotkeyMachine {
        machine_with(&[KeyQ], |c| c.feed = true)
    }

    #[test]
    fn tab_opens_the_feed_only_when_player_clips_are_on() {
        let mut m = machine(&[]);
        arm(&mut m, 0);
        release_trigger(&mut m, 1);
        assert_eq!(down(&mut m, Tab, 2), (false, vec![]), "Tab passes through to the game");
        let mut m = feed_machine();
        open_feed(&mut m, 0);
    }

    #[test]
    fn feed_keys_move_preview_dismiss_and_bind() {
        let mut m = feed_machine();
        open_feed(&mut m, 0);
        assert_eq!(down(&mut m, ArrowDown, 10), (true, vec![Action::FeedMove(1)]));
        assert_eq!(down(&mut m, ArrowDown, 40), (true, vec![Action::FeedMove(1)]), "arrows repeat");
        up(&mut m, ArrowDown, 50);
        assert_eq!(down(&mut m, ArrowUp, 60), (true, vec![Action::FeedMove(-1)]));
        up(&mut m, ArrowUp, 61);
        assert_eq!(down(&mut m, Space, 70), (true, vec![Action::FeedPreview]));
        assert_eq!(down(&mut m, Space, 80), (true, vec![]), "Space doesn't repeat");
        up(&mut m, Space, 81);
        assert_eq!(down(&mut m, Delete, 90), (true, vec![Action::FeedDismiss]));
        up(&mut m, Delete, 91);
        assert_eq!(down(&mut m, Backspace, 92), (true, vec![Action::FeedDismiss]));
        up(&mut m, Backspace, 93);
        assert_eq!(down(&mut m, ShiftLeft, 94), (true, vec![]), "other keys are swallowed");
        up(&mut m, ShiftLeft, 95);
        // Any slot key, bound or not (here a new punctuation key), saves + binds.
        let slash = Slot::from_key(Slash).unwrap();
        assert_eq!(down(&mut m, Slash, 100), (true, vec![Action::FeedSave(Some(slash)), Action::Disarmed]));
        assert_eq!(up(&mut m, Slash, 101), (true, vec![]));
        assert!(!m.is_armed());
    }

    #[test]
    fn feed_enter_saves_and_tab_goes_back_to_the_grid() {
        let mut m = feed_machine();
        open_feed(&mut m, 0);
        assert_eq!(down(&mut m, Tab, 10), (true, vec![Action::ShowHud]));
        up(&mut m, Tab, 11);
        assert!(m.is_armed() && !m.is_in_feed());
        // Back on the grid, bound Q plays as usual.
        let q_slot = Slot::from_key(KeyQ).unwrap();
        assert_eq!(down(&mut m, KeyQ, 12), (true, vec![Action::Play(q_slot), Action::Disarmed]));
        up(&mut m, KeyQ, 13);

        open_feed(&mut m, 100);
        assert_eq!(down(&mut m, NumpadEnter, 110), (true, vec![Action::FeedSave(None), Action::Disarmed]));
        assert_eq!(up(&mut m, NumpadEnter, 111), (true, vec![]));
    }

    #[test]
    fn feed_closes_on_esc_stop_chord_and_timeout() {
        let mut m = feed_machine();
        open_feed(&mut m, 0);
        assert_eq!(down(&mut m, Escape, 10), (true, vec![Action::Disarmed]));
        up(&mut m, Escape, 11);

        open_feed(&mut m, 100);
        down(&mut m, ControlLeft, 110);
        down(&mut m, AltLeft, 111);
        assert_eq!(down(&mut m, KeyX, 112), (true, vec![Action::StopAll, Action::Disarmed]));
        for k in [KeyX, AltLeft, ControlLeft] {
            up(&mut m, k, 113);
        }

        open_feed(&mut m, 200);
        assert_eq!(tick(&mut m, 202 + FEED_TIMEOUT_MS - 1), vec![]);
        assert_eq!(tick(&mut m, 202 + FEED_TIMEOUT_MS), vec![Action::Disarmed]);
    }

    #[test]
    fn layout_text_overrides_the_us_fallback() {
        let mut m = machine(&[]);
        start_search(&mut m, 0);
        // AZERTY: the physical Q key types "a".
        let d = m.on_key_text(KeyQ, true, 10, Some('a'));
        assert_eq!(d.actions.iter().collect::<Vec<_>>(), vec![Action::SearchQuery(q("a"))]);
    }

    #[test]
    fn backspace_and_arrows_edit_and_move_with_auto_repeat() {
        let mut m = machine(&[]);
        start_search(&mut m, 0);
        down(&mut m, KeyA, 10);
        up(&mut m, KeyA, 11);
        down(&mut m, KeyB, 12);
        up(&mut m, KeyB, 13);
        assert_eq!(down(&mut m, Backspace, 14), (true, vec![Action::SearchQuery(q("a"))]));
        assert_eq!(down(&mut m, Backspace, 15), (true, vec![Action::SearchQuery(q(""))]));
        // Nothing left to delete: no action, still searching (no stop-all).
        assert_eq!(down(&mut m, Backspace, 16), (true, vec![]));
        up(&mut m, Backspace, 17);
        assert_eq!(down(&mut m, ArrowDown, 18), (true, vec![Action::SearchMove(1)]));
        assert_eq!(down(&mut m, ArrowDown, 19), (true, vec![Action::SearchMove(1)]));
        up(&mut m, ArrowDown, 20);
        assert_eq!(down(&mut m, ArrowUp, 21), (true, vec![Action::SearchMove(-1)]));
        // Letters don't auto-repeat.
        up(&mut m, ArrowUp, 22);
        down(&mut m, KeyC, 23);
        assert_eq!(down(&mut m, KeyC, 24), (true, vec![]));
        assert!(m.is_searching());
    }

    #[test]
    fn enter_plays_the_selection_and_esc_cancels() {
        let mut m = machine(&[]);
        start_search(&mut m, 0);
        assert_eq!(down(&mut m, NumpadEnter, 10), (true, vec![Action::SearchConfirm, Action::Disarmed]));
        assert!(!m.is_armed());
        assert_eq!(up(&mut m, NumpadEnter, 11), (true, vec![]));

        start_search(&mut m, 100);
        assert_eq!(down(&mut m, Escape, 110), (true, vec![Action::Disarmed]));
    }

    #[test]
    fn stop_chord_works_while_searching() {
        let mut m = machine(&[]);
        start_search(&mut m, 0);
        down(&mut m, ControlLeft, 10);
        down(&mut m, AltLeft, 11);
        assert_eq!(down(&mut m, KeyX, 12), (true, vec![Action::StopAll, Action::Disarmed]));
    }

    #[test]
    fn search_times_out_after_inactivity_and_keys_extend_it() {
        let mut m = machine(&[]);
        start_search(&mut m, 0);
        down(&mut m, KeyA, 15_000);
        up(&mut m, KeyA, 15_001);
        assert_eq!(tick(&mut m, 20_100), vec![]);
        assert_eq!(tick(&mut m, 15_000 + SEARCH_TIMEOUT_MS), vec![Action::Disarmed]);
    }

    #[test]
    fn query_is_bounded_and_default_text_maps_keys() {
        let mut query = Query::default();
        for _ in 0..MAX_QUERY + 5 {
            query.push('x');
        }
        assert_eq!(query.as_string().len(), MAX_QUERY);
        assert_eq!(default_text(KeyA), Some('a'));
        assert_eq!(default_text(Digit7), Some('7'));
        assert_eq!(default_text(Numpad3), Some('3'));
        assert_eq!(default_text(Space), Some(' '));
        assert_eq!(default_text(ShiftLeft), None);
        assert_eq!(default_text(F1), None);
    }

    #[test]
    fn keyset_basics() {
        let mut s = KeySet::from_keys(&[KeyA, ShiftRight]);
        assert!(s.contains(ShiftLeft));
        assert!(!s.insert(KeyA));
        assert!(s.remove(KeyA));
        assert!(!s.remove(KeyA));
        assert_eq!(s, KeySet::from_keys(&[ShiftLeft]));
        for i in 0..40u8 {
            s.insert(Slot(i % SLOT_COUNT as u8).key());
        }
        assert_eq!(s.len(), MAX_KEYS);
    }
}
