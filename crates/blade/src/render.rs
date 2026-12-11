//! The short text answers the CLI prints. Every time printed here can be
//! pasted back in as an argument.

use blade_core::model::{Author, Marker, MarkerStatus, Placement, Project, SourceStatus};
use blade_core::time::{Fps, Span, format_range, format_seconds, format_time};
use blade_core::timeline::format_speed;

use crate::project::{LogEntry, now_ms};

/// Pads every column but the last to its widest cell, two spaces apart.
pub fn table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0; cols];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let mut out = String::new();
    for row in rows {
        let mut line = String::new();
        for (i, cell) in row.iter().enumerate() {
            if i + 1 == row.len() {
                line.push_str(cell);
            } else {
                line.push_str(&format!("{cell:<w$}  ", w = widths[i]));
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// `29.97`, `30`.
pub fn fps_label(fps: Fps) -> String {
    if fps.den == 1 {
        fps.num.to_string()
    } else {
        format!("{:.2}", fps.as_f64())
    }
}

/// `4s ago`, `3m ago`, `2h ago`, `5d ago`.
pub fn ago(at_ms: i64) -> String {
    let secs = ((now_ms() - at_ms) / 1000).max(0);
    match secs {
        0..60 => format!("{secs}s ago"),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

pub fn who(by: Author, agent: Option<&str>) -> String {
    match by {
        Author::You => "you".into(),
        Author::Agent => agent.unwrap_or("agent").into(),
    }
}

pub fn status(project: &Project, path: &str, last: Option<&LogEntry>, jobs: &[String]) -> String {
    let fps = project.fps;
    let len = project.timeline.len();
    let used: std::collections::BTreeSet<&str> = project
        .timeline
        .clips
        .iter()
        .map(|c| c.source.as_str())
        .collect();
    let open = project
        .markers
        .iter()
        .filter(|m| m.status == MarkerStatus::Open)
        .count();
    let mut rows = vec![
        vec!["project".into(), format!("{}  {path}", project.name)],
        vec![
            "rev".into(),
            match last {
                Some(e) => format!(
                    "{}  {}: {}, {}",
                    project.rev,
                    who(e.by, e.agent.as_deref()),
                    e.summary,
                    ago(e.at)
                ),
                None => project.rev.to_string(),
            },
        ],
        vec![
            "length".into(),
            format!(
                "{}  {len} frames, {} fps, {}",
                format_time(len, fps),
                fps_label(fps),
                project.size
            ),
        ],
        vec![
            "clips".into(),
            format!(
                "{} from {} of {} sources",
                project.timeline.clips.len(),
                used.len(),
                project.sources.len()
            ),
        ],
        vec![
            "markers".into(),
            format!("{open} open, {} done", project.markers.len() - open),
        ],
    ];
    if let Some(voices) = crate::voice::status_line(project) {
        rows.push(vec!["voices".into(), voices]);
    }

    let problems = source_problems(project);
    if !problems.is_empty() {
        rows.push(vec!["sources".into(), problems.join("; ")]);
    }
    if !jobs.is_empty() {
        rows.push(vec!["jobs".into(), jobs.join(", ")]);
    }
    table(&rows)
}

/// One line for each source whose file is missing or changed, with the fix.
pub fn source_problems(project: &Project) -> Vec<String> {
    project
        .sources
        .iter()
        .filter_map(|s| match s.status {
            SourceStatus::Ok => None,
            SourceStatus::Offline => Some(format!(
                "{} {} is missing from {}. Fix: blade relink {} <new path>",
                s.id, s.name, s.path, s.id
            )),
            SourceStatus::Changed => Some(format!(
                "{} {} changed on disk since it was added. Frames may not match. Check it, or relink {} to the original",
                s.id, s.name, s.id
            )),
        })
        .collect()
}

pub fn timeline(project: &Project, within: Option<Span>) -> String {
    let fps = project.fps;
    let mut rows = vec![
        vec![
            "#",
            "clip",
            "start",
            "end",
            "length",
            "source",
            "source range",
            "",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>(),
    ];
    for (i, (start, clip)) in project.timeline.placed().enumerate() {
        let end = start + clip.len();
        if let Some(w) = within
            && (end <= w.start || start >= w.end)
        {
            continue;
        }
        let name = project
            .source(&clip.source)
            .map(|s| s.name.as_str())
            .unwrap_or("?");
        rows.push(vec![
            (i + 1).to_string(),
            clip.id.clone(),
            format_time(start, fps),
            format_time(end, fps),
            format_seconds(clip.len(), fps),
            format!("{} {name}", clip.source),
            format_range(Span::new(clip.src_in, clip.src_out), fps),
            [
                clip.length.map(|_| format_speed(clip.speed())),
                clip.muted.then(|| "muted".to_string()),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  "),
        ]);
    }
    if rows.len() == 1 {
        return "timeline is empty. Add footage: blade add <files>".into();
    }
    table(&rows)
}

pub fn sources(project: &Project) -> String {
    let fps = project.fps;
    let mut rows = Vec::new();
    for s in &project.sources {
        let video = s
            .video
            .as_ref()
            .map(|v| {
                format!(
                    "{} {}x{} {:.2}{}",
                    v.codec,
                    v.width,
                    v.height,
                    v.rate,
                    if v.variable_rate { " vfr" } else { "" }
                )
            })
            .unwrap_or_else(|| "no video".into());
        let audio = s
            .audio
            .as_ref()
            .map(|a| format!("{} {}k {}ch", a.codec, a.sample_rate / 1000, a.channels))
            .unwrap_or_else(|| "no audio".into());
        let status = format!("{:?}", s.status).to_lowercase();
        rows.push(vec![
            s.id.clone(),
            s.name.clone(),
            format_time(s.frames, fps),
            video,
            audio,
            status,
        ]);
    }
    if rows.is_empty() {
        return "no sources. Add footage: blade add <files>".into();
    }
    table(&rows)
}

pub fn log(entries: &[LogEntry]) -> String {
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|e| {
            vec![
                format!("rev {}", e.rev),
                who(e.by, e.agent.as_deref()),
                ago(e.at),
                e.summary.clone(),
            ]
        })
        .collect();
    table(&rows)
}

/// Where a marker is now, as text.
pub fn place(project: &Project, marker: &Marker) -> String {
    let fps = project.fps;
    match project.place(marker) {
        Placement::Point(t) => format_time(t, fps),
        Placement::Range(span) => format_range(span, fps),
        Placement::PartlyCut(t) => format!("{} (partly cut)", format_time(t, fps)),
        Placement::Off => format!("off timeline (was {})", format_time(marker.seen, fps)),
    }
}

pub fn markers(project: &Project, list: &[&Marker]) -> String {
    if list.is_empty() {
        return "no markers".into();
    }
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|m| {
            let replies = match m.thread.len() {
                0 => String::new(),
                1 => "  [1 reply]".into(),
                n => format!("  [{n} replies]"),
            };
            vec![
                m.id.clone(),
                format!("{:?}", m.status).to_lowercase(),
                place(project, m),
                who(m.by, m.agent.as_deref()),
                format!("{}{replies}", m.text),
            ]
        })
        .collect();
    table(&rows)
}

pub fn marker(project: &Project, m: &Marker) -> String {
    let mut out = format!(
        "{}  {}  {}  {}\n{}",
        m.id,
        format!("{:?}", m.status).to_lowercase(),
        place(project, m),
        who(m.by, m.agent.as_deref()),
        m.text
    );
    for reply in &m.thread {
        out.push_str(&format!(
            "\n  {}: {}",
            who(reply.by, reply.agent.as_deref()),
            reply.text
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_pad_all_but_the_last_column() {
        let rows = vec![
            vec!["a".into(), "bbb".into(), "x".into()],
            vec!["cc".into(), "d".into(), "long last".into()],
        ];
        assert_eq!(table(&rows), "a   bbb  x\ncc  d    long last");
    }
}
