//! Read-only guide discovery for a Ray Reconstruction integration.
//! Keep metadata only. No resource references or descriptors survive a frame
//! as a side effect of the probe.
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use windows::core::Interface;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Surface {
    title: usize,
    host: usize,
    format: i32,
    view_format: i32,
    size: [u32; 2],
}

#[derive(Debug, PartialEq, Eq)]
struct Binding {
    frame_hint: u64,
    list: u64,
    depth: Surface,
    targets: Vec<Surface>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Resolve {
    frame_hint: u64,
    list: u64,
    shader: String,
    views: Vec<(String, Surface)>,
}

#[derive(Default)]
struct Recent {
    bindings: VecDeque<Binding>,
    resolves: VecDeque<Resolve>,
}

static RECENT: Mutex<Option<Recent>> = Mutex::new(None);

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("LARP_RR_GUIDE_PROBE").is_some_and(|v| v == "1"))
}

pub(crate) fn resolve_shader(hash: &str) -> bool {
    matches!(
        hash,
        "a6478bc7f3711c07"
            | "bb85ae39b74872a7"
            | "3b91b8b7fbd36f87"
            | "4be59685cba35bdf"
            | "63381c3250b287fa"
            | "41d9434155880e8a"
            | "6d7fe7745ab9c6d8"
            | "71883e40620a567a"
            | "6547aeeef562cc81"
            | "b8b848e6fed7f700"
            | "e57ca0144ecd8f70"
            | "d101b70715dbf2ce"
    )
}

fn surface(resource: crate::object::This, format: i32) -> Option<Surface> {
    let copy = crate::resource::host_copy_made(resource)?;
    // SAFETY: a live resource held by the copied Arc while its description is read.
    let desc = unsafe { copy.texture.GetDesc() };
    Some(Surface {
        title: resource as usize,
        host: copy.texture.as_raw() as usize,
        format: desc.Format.0,
        view_format: if format == 0 { desc.Format.0 } else { format },
        size: [u32::try_from(desc.Width).ok()?, desc.Height],
    })
}

fn push_recent<T: PartialEq>(queue: &mut VecDeque<T>, value: T) {
    if queue.back() == Some(&value) {
        return;
    }
    if queue.len() >= 96 {
        queue.pop_front();
    }
    queue.push_back(value);
}

pub(crate) fn bind(
    list: u64,
    targets: &[crate::descriptor::RtvRecord],
    depth: crate::object::This,
) {
    if !enabled() || targets.len() < 4 || depth.is_null() {
        return;
    }
    let Some(depth) = surface(depth, 0) else {
        return;
    };
    let Some(targets) = targets
        .iter()
        .map(|r| surface(r.resource, r.desc().map_or(0, |d| d.Format.0)))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    if !targets.iter().all(|s| s.size == depth.size) {
        return;
    }
    let sample = Binding {
        frame_hint: crate::queue::presented() + 1,
        list,
        depth,
        targets,
    };
    let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    push_recent(
        &mut recent.get_or_insert_with(Recent::default).bindings,
        sample,
    );
}

type SurfaceViews = Vec<(String, Surface)>;

pub(crate) const INDIRECT_COMPOSITE_PS: &str = "456f02b52910aabc";

fn describe_views(records: Vec<(String, crate::descriptor::View)>) -> SurfaceViews {
    use crate::descriptor::View;
    records
        .into_iter()
        .filter_map(|(label, view)| {
            let resolved = crate::descriptor::host::placed_texture(&view);
            let (this, access, desc) = match resolved.as_ref().unwrap_or(&view) {
                View::Shader(r, desc) => (*r, "srv", desc),
                View::Unordered(r, _, desc) => (*r, "uav", desc),
                _ => return None,
            };
            Some((
                format!("{label} {access}"),
                surface(
                    this as crate::object::This,
                    desc.as_ref().map_or(0, |d| d[0] as i32),
                )?,
            ))
        })
        .collect()
}

pub(crate) fn resolve(list: u64, shader: &str, records: Vec<(String, crate::descriptor::View)>) {
    let views = describe_views(records);
    let sample = Resolve {
        frame_hint: crate::queue::presented() + 1,
        list,
        shader: shader.to_owned(),
        views,
    };
    if lineage_active() {
        add_event(list, Event::Resolve(sample.clone()));
    }
    let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    push_recent(
        &mut recent.get_or_insert_with(Recent::default).resolves,
        sample,
    );
}

pub(crate) fn report(
    list: u64,
    depth: crate::object::This,
    vectors: crate::object::This,
    render: [u32; 2],
) {
    if !enabled() {
        return;
    }
    let depth = surface(depth, 0);
    let vectors = surface(vectors, 0);
    let recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    tracing::info!(
        list,
        ?render,
        ?depth,
        ?vectors,
        "RR probe: DLSS evaluation inputs"
    );
    if let Some(recent) = recent.as_ref() {
        let bound: Vec<_> = recent
            .bindings
            .iter()
            .rev()
            .filter(|b| b.depth.size == render)
            .take(10)
            .collect();
        let passes: Vec<_> = recent.resolves.iter().rev().take(12).collect();
        for b in bound {
            tracing::info!(same_depth = depth.is_some_and(|d| d.host == b.depth.host), binding = ?b,
                "RR probe: render-size G-buffer candidate");
        }
        for pass in passes {
            tracing::info!(resolve = ?pass, "RR probe: resolve shader and named textures");
        }
        let frame_hint = crate::queue::presented() + 1;
        let hit = recent.resolves.iter().rev().find(|pass| {
            pass.shader == "63381c3250b287fa" && pass.frame_hint.abs_diff(frame_hint) <= 2
        });
        tracing::info!(reflection_filter_seen = hit.is_some(), candidate = ?hit,
            "RR probe: recent reflection filter and hit-distance candidate");
    }
}

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
static LINEAGE_DONE: AtomicBool = AtomicBool::new(false);
static LINEAGE: Mutex<Option<Lineage>> = Mutex::new(None);

#[derive(PartialEq, Eq)]
enum Event {
    Resolve(Resolve),
    Writer {
        pipeline: String,
        target: Surface,
        // None for general writers. Some(empty) means we inspected the
        // composite's bindings but resolved no texture views.
        composite_inputs: Option<SurfaceViews>,
    },
    Dlss {
        colour: usize,
        render: [u32; 2],
        frame: u64,
    },
}

#[derive(Default)]
struct Lineage {
    pending: BTreeMap<u64, Vec<Event>>,
    submitted: VecDeque<(u64, Event)>,
    next_report: u64,
    reports: u32,
}

pub(crate) fn lineage_active() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("LARP_RR_LINEAGE").is_some_and(|v| v == "1"))
        && !LINEAGE_DONE.load(Ordering::Relaxed)
}

fn add_event(list: u64, event: Event) {
    let mut guard = LINEAGE.lock().unwrap_or_else(|e| e.into_inner());
    let lineage = guard.get_or_insert_with(Lineage::default);
    if lineage.pending.len() > 2048 {
        lineage.pending.pop_first();
    }
    let commands = lineage.pending.entry(list).or_default();
    if commands.last() == Some(&event) {
        return;
    }
    if commands.len() >= 32 {
        let generic = |event: &Event| {
            matches!(
                event,
                Event::Writer {
                    composite_inputs: None,
                    ..
                }
            )
        };
        if let Some(index) = commands.iter().position(generic) {
            commands.remove(index);
        } else if generic(&event) {
            return;
        } else {
            commands.remove(0);
        }
    }
    commands.push(event);
}

pub(crate) fn colour_writer(
    list: u64,
    pipeline: &str,
    targets: &[usize],
    composite_views: Option<Vec<(String, crate::descriptor::View)>>,
) {
    let composite_inputs = composite_views.map(describe_views);
    for &target in targets {
        if let Some(target) = surface(target as crate::object::This, 0)
            && matches!(target.format, 9..=10 | 26 | 67)
            && target.size[0] >= 960
            && target.size[1] >= 540
        {
            add_event(
                list,
                Event::Writer {
                    pipeline: pipeline.to_owned(),
                    target,
                    composite_inputs: composite_inputs.clone(),
                },
            );
        }
    }
}

pub(crate) fn evaluation(list: u64, colour: usize, render: [u32; 2]) {
    if lineage_active() {
        add_event(
            list,
            Event::Dlss {
                colour,
                render,
                frame: crate::queue::presented() + 1,
            },
        );
    }
}

pub(crate) fn submitted(lists: &[&crate::host::HostList]) {
    if !lineage_active() {
        return;
    }
    let mut guard = LINEAGE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(lineage) = guard.as_mut() else {
        return;
    };
    for list in lists {
        let id = list.id();
        let Some(events) = lineage.pending.remove(&id) else {
            continue;
        };
        for event in events {
            if let Event::Dlss {
                colour,
                render,
                frame,
            } = event
            {
                if frame >= lineage.next_report && render == [1280, 720] {
                    lineage.report(id, colour, frame);
                }
            } else {
                if lineage.submitted.len() == 768 {
                    lineage.submitted.pop_front();
                }
                lineage.submitted.push_back((id, event));
            }
        }
    }
}

impl Lineage {
    fn distance_producer(
        &self,
        filter_index: usize,
        distance: &Surface,
        frame: u64,
    ) -> Option<(u64, &str)> {
        // Events are appended in submitted-list and recording order.
        // Stop at the filter command itself, including any earlier writes
        // in that list and excluding any later writes to the same texture.
        self.submitted
            .iter()
            .take(filter_index)
            .rev()
            .find_map(|(list, event)| {
                if let Event::Resolve(pass) = event
                    && pass.frame_hint.abs_diff(frame) <= 2
                    && pass.views.iter().any(|(name, s)| {
                        name.starts_with("ray-trace distance output")
                            && s.title == distance.title
                            && s.host == distance.host
                            && s.size == distance.size
                    })
                {
                    return Some((*list, pass.shader.as_str()));
                }
                None
            })
    }

    fn report(&mut self, dlss_list: u64, colour: usize, frame: u64) {
        let window = self.submitted.iter();
        let last_filter = window
            .clone()
            .enumerate()
            .rev()
            .find_map(|(index, (list, event))| {
                if let Event::Resolve(pass) = event
                    && pass.shader == "63381c3250b287fa"
                    && pass.frame_hint.abs_diff(frame) <= 2
                {
                    return Some((index, *list, pass));
                }
                None
            });
        if frame < 300 || last_filter.is_none() {
            return;
        }
        let (filter_index, filter_list, filter) = last_filter.unwrap();
        let distance = filter
            .views
            .iter()
            .find(|(name, _)| name.starts_with("reflection-distance input"))
            .map(|(_, surface)| surface);
        let producer =
            distance.and_then(|distance| self.distance_producer(filter_index, distance, frame));
        let composite = window.clone().rev().find_map(|(list, event)| match event {
            Event::Writer {
                target,
                composite_inputs: Some(inputs),
                ..
            } if target.host == colour => Some((*list, target, inputs)),
            _ => None,
        });
        if let Some((list, target, inputs)) = composite {
            tracing::info!(
                frame,
                list,
                ?target,
                ?inputs,
                "RR lineage: PS_CompositeIndirectDrawBlend bound textures"
            );
        }
        let writers: Vec<_> = window
            .rev()
            .filter_map(|(list, event)| match event {
                Event::Writer {
                    pipeline, target, ..
                } if target.host == colour => Some((*list, pipeline.as_str())),
                Event::Resolve(pass)
                    if pass
                        .views
                        .iter()
                        .any(|(name, s)| name.ends_with(" uav") && s.host == colour) =>
                {
                    Some((*list, pass.shader.as_str()))
                }
                _ => None,
            })
            .take(8)
            .collect();
        tracing::info!(
            frame,
            dlss_list,
            filter_list,
            ?distance,
            ?producer,
            composite_seen = composite.is_some(),
            colour,
            ?writers,
            "RR lineage: submitted distance and scene-colour references"
        );
        self.next_report = frame + 600;
        self.reports += 1;
        if self.reports >= 4 {
            LINEAGE_DONE.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_producer_uses_command_order_inside_the_filter_list() {
        let distance = Surface {
            title: 11,
            host: 22,
            format: 41,
            view_format: 41,
            size: [640, 360],
        };
        let pass = |shader: &str, label: &str, surface: Surface| {
            Event::Resolve(Resolve {
                frame_hint: 5764,
                list: 42,
                shader: shader.to_owned(),
                views: vec![(label.to_owned(), surface)],
            })
        };
        let mut lineage = Lineage::default();
        lineage.submitted.push_back((
            42,
            pass(
                "same-list producer",
                "ray-trace distance output t1+18",
                distance,
            ),
        ));
        lineage.submitted.push_back((
            42,
            pass("filter", "reflection-distance input t1+7", distance),
        ));
        lineage.submitted.push_back((
            42,
            pass("too late", "ray-trace distance output t1+18", distance),
        ));

        assert_eq!(
            lineage.distance_producer(1, &distance, 5764),
            Some((42, "same-list producer"))
        );
        assert_eq!(lineage.distance_producer(0, &distance, 5764), None);
        assert_eq!(
            lineage.distance_producer(
                1,
                &Surface {
                    host: 23,
                    ..distance
                },
                5764
            ),
            None
        );
    }
}
