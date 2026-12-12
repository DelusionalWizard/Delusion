//! The settings menu over the game: toggled with F10, driven by a pad's
//! d-pad or left stick, A and B and the shoulders, or by the keyboard's
//! arrows, Enter, Escape, Tab and the page keys (`crate::modules::gameinput`
//! gives the buttons held at each of its polls). While it is open, and
//! until everything is let go after it closes, the title is given no pad
//! or keyboard input. Drawn by `larp_gpu::overlay`.

use std::time::{Duration, Instant};

use larp_core::localization::Locale;
use larp_core::mods::{Change as ModChange, Entry as ModEntry};
use larp_game::settings::{Page, When};
use larp_gpu::overlay::{self, Band, Panel, Row, Span, Tone};

use super::{Pick, QUEUED, State, file, save, state};
use crate::modules::{gameinput::mnk, mod_files};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
pub const TOGGLE: u32 = 0x100;

fn locale() -> Locale {
    static LOCALE: std::sync::OnceLock<Locale> = std::sync::OnceLock::new();
    *LOCALE.get_or_init(|| Locale::from_tag(&std::env::var("LARP_UI_LANGUAGE").unwrap_or_default()))
}

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

const COLUMNS: u16 = 76;
/// Options shown at once; the list scrolls past them.
const VISIBLE: usize = 14;
const LABEL_AT: u16 = 2;
const VALUE_AT: u16 = 34;
const WHEN_AT: u16 = 60;
/// Rows of the selected option's description.
const ABOUT_ROWS: usize = 4;
/// Rows of when its change takes effect.
const EFFECT_ROWS: usize = 2;

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    page: usize,
    /// Per page: the option the cursor is on and the first one shown.
    cursor: [usize; PAGE_COUNT],
    top: [usize; PAGE_COUNT],
    mods: Vec<ModEntry>,
    binding_slot: usize,
    capturing: bool,
    capture_ready: bool,
    /// While a value is being chosen: its index in the option's picks
    /// (0 the default).
    edit: Option<usize>,
    /// What was held at the last poll.
    held: u32,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Closed, and the title gets nothing until buttons are released or the deadline elapses.
    swallow_until: Option<Instant>,
    /// A line for the next panel (a refused change).
    note: Option<String>,
}

const MODS_PAGE: usize = 3;
const PAGE_COUNT: usize = 4;
const PAGES: [Page; 2] = [Page::Picture, Page::Untested];

/// The options of page `page`, by index into the state's: not one given
/// at the launch alone.
fn on_page(s: &State, page: usize) -> Vec<usize> {
    (0..s.opts.len())
        .filter(|&i| s.opts[i].def.page == PAGES[page] && !s.opts[i].def.at_launch())
        .collect()
}

/// Where `pick` stands in an option's picks: the default first.
fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

/// The menu's share of a poll of the input: `held`, the actions held now,
/// and whether anything at all is pressed. True if the title is to get no
/// input from this poll.
pub fn input(held: u32, anything: bool) -> bool {
    input_keys(held, anything, &[])
}

pub fn input_keys(held: u32, anything: bool, keys: &[u8]) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    let pressed = held & !s.menu.held;
    s.menu.held = held;
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close(s);
        } else {
            s.menu.open = true;
            s.menu.swallow_until = None;
            if s.menu.page == MODS_PAGE {
                refresh_mods(s);
            }
            show(s);
        }
        return true;
    }
    if !s.menu.open {
        if let Some(until) = s.menu.swallow_until
            && anything
            && Instant::now() < until
        {
            return true;
        }
        s.menu.swallow_until = None;
        return false;
    }
    if s.menu.capturing {
        if !s.menu.capture_ready {
            if keys.is_empty() && held == 0 {
                s.menu.capture_ready = true;
                mnk::capture(true);
            }
            return true;
        }
        let key = mnk::captured_key().or_else(|| keys.first().copied());
        if let Some(key) = key {
            if !matches!(key, 0x78 | 0x79) {
                s.menu.capturing = false;
                mnk::capture(false);
                if key != 0x1b {
                    let (id, _) = mnk::CONTROL_ROWS[s.menu.cursor[2] - 1];
                    let input = (key != 0x2e).then_some(key);
                    s.menu.note = Some(match mnk::rebind(id, s.menu.binding_slot, input) {
                        Ok(()) => "Binding saved and applied.".into(),
                        Err(error) => error,
                    });
                }
                show(s);
            }
        } else if pressed & BACK != 0 {
            s.menu.capturing = false;
            mnk::capture(false);
            show(s);
        }
        return true;
    }
    let now = Instant::now();
    let mut act = pressed;
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    if act != 0 {
        act_on(s, act);
        if s.menu.open {
            show(s);
        }
    }
    true
}

fn close(s: &mut State) {
    s.menu.open = false;
    s.menu.capturing = false;
    mnk::capture(false);
    s.menu.edit = None;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.swallow_until = Some(Instant::now() + Duration::from_millis(400));
    overlay::hide();
}

fn act_on(s: &mut State, act: u32) {
    let page = s.menu.page;
    if page == MODS_PAGE {
        act_on_mods(s, act);
        return;
    }
    if page == 2 {
        let count = mnk::CONTROL_ROWS.len() + 1;
        let mut at = s.menu.cursor[2];
        s.menu.note = None;
        if act & UP != 0 { at = (at + count - 1) % count; }
        else if act & DOWN != 0 { at = (at + 1) % count; }
        else if act & LEFT != 0 { s.menu.binding_slot = 0; }
        else if act & RIGHT != 0 { s.menu.binding_slot = 1; }
        else if act & PREV_PAGE != 0 { s.menu.page = 1; }
        else if act & NEXT_PAGE != 0 {
            s.menu.page = MODS_PAGE;
            refresh_mods(s);
        }
        else if act & BACK != 0 { close(s); }
        else if act & CONFIRM != 0 && at == 0 {
            s.menu.note = Some(match mnk::toggle_native() {
                Ok(()) => "Native action setting saved.".into(),
                Err(error) => error,
            });
        } else if act & CONFIRM != 0 {
            s.menu.capturing = true;
            s.menu.capture_ready = false;
            mnk::capture(false);
        }
        s.menu.cursor[2] = at;
        s.menu.top[2] = s.menu.top[2].min(at).max((at + 1).saturating_sub(VISIBLE));
        return;
    }
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let Some(&o) = list.get(at) else { return };
    s.menu.note = None;
    if let Some(e) = s.menu.edit {
        let n = s.opts[o].def.choices.len() + 1;
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some((e + n - 1) % n);
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some((e + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            change(s, o, pick(e));
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }
    if act & UP != 0 {
        s.menu.cursor[page] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[page] = (at + 1) % list.len();
    } else if act & (LEFT | PREV_PAGE) != 0 {
        s.menu.page = (page + PAGE_COUNT - 1) % PAGE_COUNT;
        if s.menu.page == MODS_PAGE {
            refresh_mods(s);
        }
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = (page + 1) % PAGE_COUNT;
    } else if act & CONFIRM != 0 {
        match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
            Some(var) => {
                s.menu.note = Some(format!(
                    "Fixed by {var} in the environment: not changed here."
                ))
            }
            None => s.menu.edit = Some(index(s.opts[o].wanted)),
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }
    // The cursor's row stays in view.
    let page = s.menu.page;
    let at = s.menu.cursor[page];
    let top = &mut s.menu.top[page];
    if at < *top {
        *top = at;
    } else if at >= *top + VISIBLE {
        *top = at + 1 - VISIBLE;
    }
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the title at once or at the next start.
fn change(s: &mut State, o: usize, to: Pick) {
    let opt = &mut s.opts[o];
    if opt.wanted == to {
        return;
    }
    let (was, def) = (opt.text(opt.wanted), opt.def);
    opt.wanted = to;
    let text = to.map_or("default", |i| def.choices[i].text);
    // The file as it is now: a change the launcher wrote while the game ran stays.
    if let Ok(now) = std::fs::read_to_string(&s.path) {
        s.file = file::File::parse(&now);
    }
    s.file.set(def.key, text, def.page);
    let saved = match save(&s.path, &s.file.text()) {
        Ok(()) => format!("written to {}", s.path.display()),
        Err(e) => format!("not written to {} ({e})", s.path.display()),
    };
    let opt = &mut s.opts[o];
    let when = match opt.when(s.live) {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def.target, to.map(|i| def.choices[i].value));
            if w == When::Now { "at once, by the layer" } else { "at the title's frame reset, which the layer asks for" }
                .to_owned()
        }
        w @ (When::Now | When::Reset) => {
            opt.queued = Some(to);
            QUEUED.store(true, std::sync::atomic::Ordering::Release);
            if w == When::Now { "at once" } else { "at once, by the title's frame reset" }.to_owned()
        }
        When::Start(why) => format!("at the next start ({why})"),
    };
    println!(
        "settings       menu: {} {} -> {}, {when}; {saved}",
        def.key,
        was,
        opt.text(to)
    );
}

/// Words of `text` in lines of at most `width` characters.
fn capital(t: &str) -> String {
    let mut c = t.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let translated = locale().message(text);
    if locale().tag() == "zh-CN" {
        let mut chars = translated.chars();
        let width = width * 2 / 3;
        return std::iter::from_fn(|| {
            let line: String = chars.by_ref().take(width).collect();
            (!line.is_empty()).then_some(line)
        }).collect();
    }
    let mut lines = vec![String::new()];
    for word in translated.split_whitespace() {
        let line = lines.last_mut().expect("one line at least");
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(word.to_owned());
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines
}

fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
    Span {
        column,
        text: locale().message(&text.into()).into_owned(),
        tone,
    }
}

fn details(rows: &mut Vec<Row>, message: &str, tone: Tone) {
    for text in wrap(message, (COLUMNS - 2) as usize).into_iter().take(2) {
        rows.push(row(Band::Plain, vec![span(2, text, tone)]));
    }
}

fn row(band: Band, spans: Vec<Span>) -> Row {
    Row { band, spans }
}

fn page_title(page: usize) -> Row {
    let mut spans = vec![span(1, "Settings", Tone::Heading)];
    for (index, name) in ["Picture", "Untested", "Controls", "Mods"].into_iter().enumerate() {
        let name = locale().text(name);
        let (title, tone) = if index == page {
            (format!("[{name}]"), Tone::Value)
        } else {
            (name.to_owned(), Tone::Dim)
        };
        spans.push(span(17 + 14 * index as u16, title, tone));
    }
    row(Band::Title, spans)
}

fn rule() -> Row {
    row(Band::Rule, Vec::new())
}

fn when_text(when: When) -> (&'static str, Tone) {
    match when {
        When::Now => ("now", Tone::Now),
        When::Reset => ("now, resets", Tone::Now),
        When::Start(_) => ("next start", Tone::Later),
    }
}

fn refresh_mods(s: &mut State) {
    match mod_files::mod_catalog() {
        Ok(mods) => s.menu.mods = mods,
        Err(error) => {
            s.menu.mods.clear();
            s.menu.note = Some(format!("Can't read mod list ({error})."));
        }
    }
    keep_mod_visible(&mut s.menu);
}

fn keep_mod_visible(menu: &mut Menu) {
    let at = menu.cursor[MODS_PAGE].min(menu.mods.len().saturating_sub(1));
    menu.cursor[MODS_PAGE] = at;
    menu.top[MODS_PAGE] = menu.top[MODS_PAGE].min(at).max((at + 1).saturating_sub(VISIBLE));
}

fn act_on_mods(s: &mut State, act: u32) {
    s.menu.note = None;
    if act & BACK != 0 {
        close(s);
        return;
    }
    if act & PREV_PAGE != 0 {
        s.menu.page = 2;
        return;
    }
    if act & NEXT_PAGE != 0 {
        s.menu.page = 0;
        return;
    }
    let count = s.menu.mods.len();
    if count == 0 {
        return;
    }
    let at = s.menu.cursor[MODS_PAGE];
    if act & UP != 0 {
        s.menu.cursor[MODS_PAGE] = (at + count - 1) % count;
    } else if act & DOWN != 0 {
        s.menu.cursor[MODS_PAGE] = (at + 1) % count;
    } else {
        let change = if act & CONFIRM != 0 {
            ModChange::Toggle
        } else if act & LEFT != 0 {
            ModChange::Earlier
        } else if act & RIGHT != 0 {
            ModChange::Later
        } else {
            return;
        };
        let name = s.menu.mods[at].name.clone();
        match mod_files::change_mod(&name, change) {
            Ok(mods) => {
                s.menu.cursor[MODS_PAGE] = mods.iter().position(|entry| entry.name == name).unwrap_or(at);
                s.menu.mods = mods;
            }
            Err(error) => s.menu.note = Some(format!("Couldn't save mod selection ({error}).")),
        }
        // A held direction should move the mod only once.
        s.menu.repeat = None;
    }
    keep_mod_visible(&mut s.menu);
}

fn show_mods(s: &State) {
    let at = s.menu.cursor[MODS_PAGE];
    let top = s.menu.top[MODS_PAGE];
    let mut rows = vec![
        page_title(MODS_PAGE),
        row(Band::Plain, vec![span(2, "Top enabled mod wins when files overlap.", Tone::Dim)]),
        rule(),
    ];
    if s.menu.mods.is_empty() {
        rows.push(row(Band::Plain, vec![span(2, "Use the launcher's Mods tab to add a mod folder.", Tone::Dim)]));
    }
    for (index, entry) in s.menu.mods.iter().enumerate().skip(top).take(VISIBLE) {
        let band = if index == at { Band::Selected } else { Band::Plain };
        let name: String = entry.name.chars().take(45).collect();
        rows.push(row(band, vec![
            span(2, format!("{}  {name}", index + 1), Tone::Text),
            span(59, if entry.enabled { "Enabled" } else { "Disabled" }, Tone::Value),
        ]));
    }
    rows.push(rule());
    let status = if mod_files::mod_restart_pending(&s.menu.mods) {
        "Load order saved. Restart the game to apply it."
    } else {
        "Mod changes apply at the next launch."
    };
    details(&mut rows, s.menu.note.as_deref().unwrap_or(status), Tone::Text);
    details(&mut rows, "Enter/A toggle   Left/right reorder   Tab or bumpers change page", Tone::Dim);
    overlay::show(Panel { columns: COLUMNS, rows });
}

/// The panel for the menu as it stands, shown from the next present.
fn show_controls(s: &State) {
    let at = s.menu.cursor[2];
    let top = s.menu.top[2];
    let mut rows = vec![
        page_title(2),
        row(Band::Plain, vec![span(2, "Action", Tone::Dim), span(37, "Primary", Tone::Dim), span(54, "Alternate", Tone::Dim)]),
        rule(),
    ];
    for index in top..top + VISIBLE {
        let selected = index == at;
        let band = if selected { Band::Selected } else { Band::Plain };
        if index == 0 {
            let value = if !crate::native_actions::installed() { "Unavailable" }
            else if mnk::native_action_settings().is_some_and(|b| b.enabled) { "On" } else { "Off" };
            rows.push(row(band, vec![span(2, "Native actions", Tone::Text), span(37, value, Tone::Value)]));
        } else if let Some((id, label)) = mnk::CONTROL_ROWS.get(index - 1) {
            let mut spans = vec![span(2, *label, Tone::Text)];
            for slot in 0..2 {
                let value = if selected && slot == s.menu.binding_slot && s.menu.capturing {
                    "Press input".to_owned()
                } else {
                    mnk::binding_label(id, slot)
                };
                let value = locale().message(&value);
                let value = if selected && slot == s.menu.binding_slot { format!("[{value}]") } else { value.into_owned() };
                spans.push(span(37 + 17 * slot as u16, value, Tone::Value));
            }
            rows.push(row(band, spans));
        }
    }
    rows.push(rule());
    let help = if s.menu.capturing {
        "Press key, mouse or wheel. Delete clears. Esc cancels."
    } else {
        "Up/down action   Left/right slot   Enter bind   Tab next page"
    };
    details(&mut rows, help, Tone::Dim);
    if let Some(note) = &s.menu.note {
        details(&mut rows, note, Tone::Text);
    }
    overlay::show(Panel { columns: COLUMNS, rows });
}

fn show(s: &State) {
    let page = s.menu.page;
    if page == MODS_PAGE {
        show_mods(s);
        return;
    }
    if page == 2 {
        show_controls(s);
        return;
    }
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let top = s.menu.top[page];
    let mut rows = vec![page_title(page)];
    let about_page = match PAGES[page] {
        Page::Picture => "Read in the title's code.",
        Page::Untested => "Read by the title; their effect on this host is not known.",
    };
    rows.push(row(
        Band::Plain,
        vec![
            span(1, about_page, Tone::Dim),
            span(WHEN_AT + 6, format!("{}/{}", at + 1, list.len()), Tone::Dim),
        ],
    ));
    rows.push(rule());
    for slot in 0..VISIBLE {
        let Some(&o) = list.get(top + slot) else {
            rows.push(row(Band::Plain, Vec::new()));
            continue;
        };
        let opt = &s.opts[o];
        let selected = top + slot == at;
        let label_tone = if selected { Tone::Heading } else { Tone::Text };
        let mut spans = vec![span(LABEL_AT, opt.def.label, label_tone)];
        match (&opt.env, s.menu.edit.filter(|_| selected)) {
            (Some((text, _)), _) => {
                spans.push(span(VALUE_AT, text.clone(), Tone::Fixed));
                spans.push(span(WHEN_AT, "environment", Tone::Fixed));
            }
            (None, Some(e)) => {
                spans.push(span(
                    VALUE_AT,
                    format!("< {} >", locale().message(&opt.text(pick(e)))),
                    Tone::Value,
                ));
                let (w, t) = when_text(opt.when(s.live));
                spans.push(span(WHEN_AT, w, t));
            }
            (None, None) => {
                spans.push(span(VALUE_AT, opt.text(opt.wanted), Tone::Value));
                let (w, t) = when_text(opt.when(s.live));
                spans.push(span(WHEN_AT, w, t));
            }
        }
        rows.push(row(
            if selected {
                Band::Selected
            } else {
                Band::Plain
            },
            spans,
        ));
    }
    rows.push(rule());
    let selected = list.get(at).map(|&o| &s.opts[o]);
    let mut about = selected.map_or_else(Vec::new, |o| wrap(o.def.about, (COLUMNS - 2) as usize));
    about.resize(ABOUT_ROWS, String::new());
    for line in about.into_iter().take(ABOUT_ROWS) {
        rows.push(row(Band::Plain, vec![span(1, line, Tone::Text)]));
    }
    let (effect, effect_tone, state_line) = match selected {
        Some(o) => match (&o.env, o.def.env) {
            (Some((text, _)), Some(var)) => (
                format!("Fixed by {var}={text} in the environment; the file's value is not used."),
                Tone::Fixed,
                String::new(),
            ),
            _ => {
                let when = o.when(s.live);
                let tone = if matches!(when, When::Now | When::Reset) {
                    Tone::Now
                } else {
                    Tone::Later
                };
                let running = if o.wanted != o.running && !matches!(when, When::Now | When::Reset) {
                    format!("This run: {}.", o.text(o.running))
                } else {
                    super::ours_status(o.def.target)
                };
                // An option whose other option leaves it nothing to do says so ([`DEPENDS`]).
                let idle = super::shared::idle_note(o.def.key, |on| {
                    s.opts.iter().find(|x| x.def.key == on).map(|x| match &x.env {
                        Some((t, _)) => t.clone(),
                        None => x.def.choices.get(x.wanted.unwrap_or(usize::MAX)).map_or("default", |c| c.text).to_owned(),
                    })
                });
                let running = match idle {
                    Some(n) if running.is_empty() => format!("{}.", capital(&locale().message(&n))),
                    Some(n) => format!("{} ({})", locale().message(&running), locale().message(&n)),
                    None => running,
                };
                (file::when(when), tone, running)
            }
        },
        None => (String::new(), Tone::Dim, String::new()),
    };
    let mut effect = wrap(&effect, (COLUMNS - 2) as usize);
    effect.resize(EFFECT_ROWS, String::new());
    for line in effect.into_iter().take(EFFECT_ROWS) {
        rows.push(row(Band::Plain, vec![span(1, line, effect_tone)]));
    }
    let line = s.menu.note.clone().unwrap_or(state_line);
    rows.push(row(Band::Plain, vec![span(1, line, Tone::Later)]));
    if s.manager.is_none() && selected.is_some_and(|o| o.def.target.in_block()) {
        let last = rows.len() - 1;
        rows[last] = row(
            Band::Plain,
            vec![span(
                1,
                "No hooks for this build: the title's settings are not changed.",
                Tone::Fixed,
            )],
        );
    }
    rows.push(rule());
    let hints = if s.menu.edit.is_some() {
        "Left/Right choose   A/Enter set   B/Esc cancel"
    } else {
        "Up/Down move   Left/Right page   A/Enter change   B/Esc close   F10 hide"
    };
    details(&mut rows, hints, Tone::Dim);
    overlay::show(Panel {
        columns: COLUMNS,
        rows,
    });
}
