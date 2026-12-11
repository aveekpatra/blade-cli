//! `blade cuts`: the joins where the picture jumps. See docs/spec/04-editing.md.

use std::sync::Arc;

use blade_core::time::{Frame, Span, format_time};
use blade_core::Result;
use serde_json::{Value, json};

use crate::commands::Args;
use blade_core::protocol::Request;
use crate::engine::Engine;
use crate::media_ops::{check_online, media_error};

/// `blade cuts [range]`: every join where the picture does not carry on,
/// with the share of pixels that differ across it.
pub fn cuts(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let (fps, found) = {
        let p = shared.lock().unwrap();
        let project = p.project();
        let within = match a.str("range") {
            Some(r) => crate::commands::range(project, r)?,
            None => Span::new(0, project.timeline.len()),
        };
        let placed: Vec<(Frame, &blade_core::timeline::Clip)> = project.timeline.placed().collect();
        let mut found = Vec::new();
        for pair in placed.windows(2) {
            let ((_, left), (at, right)) = (pair[0], pair[1]);
            let carries_on = left.source == right.source
                && (right.src_in == left.src_out || right.src_in + 1 == left.src_out);
            if carries_on || at <= within.start || at >= within.end {
                continue;
            }
            let (ls, rs) = (crate::commands::source(project, &left.source)?, crate::commands::source(project, &right.source)?);
            if ls.video.is_none() || rs.video.is_none() {
                continue;
            }
            let seconds = |f: Frame| f as f64 / project.fps.as_f64();
            found.push((
                at,
                left.id.clone(),
                right.id.clone(),
                blade_media::Join {
                    before: (check_online(ls)?, seconds(left.source_at(left.len() - 1))),
                    after: (check_online(rs)?, seconds(right.source_at(0))),
                },
            ));
        }
        (project.fps, found)
    };
    let joins: Vec<blade_media::Join> = found.iter().map(|f| f.3.clone()).collect();
    let jumps = engine.media.jumps(&joins).map_err(media_error)?;
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut seamless, mut jump, mut screen) = (0, 0, 0);
    for ((at, left, right, _), share) in found.iter().zip(&jumps) {
        let kind = if *share < 0.001 {
            seamless += 1;
            "seamless"
        } else if *share < 0.2 {
            jump += 1;
            "jump"
        } else {
            screen += 1;
            "new screen"
        };
        lines.push(format!("{}  {:>6.2}%  {kind:<10}  {left} > {right}", format_time(*at, fps), share * 100.0));
        rows.push(json!({ "at": format_time(*at, fps), "frame": at, "jump": share, "kind": kind, "before": left, "after": right }));
    }
    let head = format!(
        "{} joins: {seamless} seamless, {jump} jump, {screen} new screen. Look at each jump: blade sheet <time> --around 8",
        found.len()
    );
    lines.insert(0, head);
    Ok(json!({ "text": lines.join("\n"), "cuts": rows }))
}
