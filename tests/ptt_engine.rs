//! Push-to-talk timing through the real audio engine (needs audio devices;
//! plays a *silent* clip). Ignored by default:
//!
//! ```text
//! cargo test --test ptt_engine -- --ignored --nocapture
//! ```

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use soundbored::audio::engine::{AudioEngine, EngineCommand};
use soundbored::audio::mixer::{ClipPcm, SAMPLE_RATE};
use soundbored::config::AudioConfig;
use soundbored::input::keys::KeyCode;
use soundbored::ptt::{PttAction, PttButton, PttConfig, PttShared};

#[test]
#[ignore = "opens real audio devices"]
fn holds_ptt_for_lead_plus_clip_plus_tail() {
    let log: Arc<Mutex<Vec<(Instant, PttAction)>>> = Arc::default();
    let sink = Arc::clone(&log);
    let ptt = PttConfig { enabled: true, button: Some(PttButton::Key(KeyCode::F13)), lead_ms: 100, release_ms: 200 };
    let engine = AudioEngine::start(
        AudioConfig::default(),
        ptt,
        Arc::new(PttShared::default()),
        Arc::new(move |a| sink.lock().unwrap().push((Instant::now(), a))),
    );
    std::thread::sleep(Duration::from_millis(800)); // let streams open
    let silent = Arc::new(ClipPcm::from_interleaved_stereo(vec![0.0; SAMPLE_RATE as usize])); // 500 ms
    let t0 = Instant::now();
    engine.send(EngineCommand::Play { pcm: silent, gain: 1.0, exclusive: true });
    std::thread::sleep(Duration::from_millis(1500));
    drop(engine);

    let log = log.lock().unwrap().clone();
    let times: Vec<(u128, PttAction)> = log.iter().map(|(t, a)| (t.duration_since(t0).as_millis(), *a)).collect();
    println!("{times:?}");
    assert_eq!(times.len(), 2, "{times:?}");
    assert!(matches!(times[0].1, PttAction::Press(_)) && times[0].0 < 50);
    assert!(matches!(times[1].1, PttAction::Release(_)));
    // lead 100 + clip 500 + tail 200 ≈ 800 ms (plus output latency).
    assert!((750..1000).contains(&times[1].0), "released at {} ms", times[1].0);
}
