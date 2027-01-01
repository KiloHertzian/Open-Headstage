//! Renders raw stereo f32 through the same code as the audio callback, for the
//! offline check. `render <room.wav or -> <room|bypass> <in.f32> <out.f32>`

use headstage_android::mixer::{Mixer, Shared};
use headstage_android::room;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, mode, input, output] = args.as_slice() else {
        return Err("usage: render <room.wav or -> <room|bypass> <in.f32> <out.f32>".into());
    };
    // As recorded: the tool that checks this output knows nothing of other ears.
    let irs = room::load((file != "-").then(|| Path::new(file)), None)?;
    let samples: Vec<f32> = std::fs::read(input)
        .map_err(|e| e.to_string())?
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let shared = Shared::default();
    shared.playing.store(true, Relaxed);
    shared.bypass.store(mode == "bypass", Relaxed);
    let mut mixer = Mixer::new(room::prepare(&irs)?, &shared);
    let mut rendered = vec![0.0f32; samples.len()];
    let mut at = 0;
    for frames in [96, 192, 481, 1].into_iter().cycle() {
        let end = samples.len().min(at + 2 * frames);
        for f in samples[at..end].chunks_exact(2) {
            shared.queue.push([f[0], f[1]]).map_err(|_| "queue full")?;
        }
        mixer.render(&shared, &mut rendered[at..end]);
        at = end;
        if at == samples.len() {
            break;
        }
    }
    let bytes: Vec<u8> = rendered.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(output, bytes).map_err(|e| e.to_string())
}
