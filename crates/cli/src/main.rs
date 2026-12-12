//! `etk`: test the engine on real drawings from the command line.
//!
//! ```text
//! etk info <file.dwg>              (fonts: ETK_FONT_DIRS, separated like PATH)
//! etk render <file.dwg> <out.png> [--view saved|content|extents|cluster:N|rect:x0,y0,x1,y1] [--size 1920x1080] [--light] [--wide-lines] [--repeat N]
//! etk rooms <file.dwg> [--view …] [--unit m|cm|mm] [--setup <setup.json>] [--items <bill.xlsx>] [--floor <name>] [--xlsx <out.xlsx>]
//! etk items <bill.xlsx> [--json]   (the office's item list, as the app imports it)
//! ```

use std::time::Instant;

use anyhow::{Context, bail};
use etk_drawing::{Drawing, LoadOptions, Rect, load};
use etk_viewport::{Camera, CanvasStyle, file_visibility, render_view};

/// What the tool takes, shown for `--help` and for a command it doesn't know.
const USAGE: &str = "usage:\n  etk info <file.dwg>\n  etk render <file.dwg> <out.png> [--view saved|content|extents|cluster:N|rect:x0,y0,x1,y1] [--size WxH] [--light] [--wide-lines] [--repeat N]\n  etk rooms <file.dwg> [--view …] [--unit m|cm|mm] [--setup <setup.json>] [--items <bill.xlsx>] [--floor <name>] [--xlsx <out.xlsx>] [--json <out.json>]\n  etk items <bill.xlsx> [--json]";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Asked for anywhere, help is help: never a file named "--help".
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some("info") => info(args.get(1).context("usage: etk info <file.dwg>")?),
        Some("render") => render(&args[1..]),
        Some("rooms") => rooms(&args[1..]),
        Some("items") => items(&args[1..]),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn open(path: &str) -> anyhow::Result<Drawing> {
    // Font folders as for the app: ETK_FONT_DIRS, separated like PATH.
    let font_dirs = std::env::var_os("ETK_FONT_DIRS").map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    load(path, &LoadOptions { font_dirs, ..Default::default() }).with_context(|| format!("could not open {path}"))
}

fn info(path: &str) -> anyhow::Result<()> {
    let d = open(path)?;
    let t = d.timings;
    println!("{}", d.path.display());
    println!(
        "open {:.0} ms (read {:.0}, compile {:.0}, build {:.0}, index {:.0})",
        t.total_ms(),
        t.read_ms,
        t.compile_ms,
        t.build_ms,
        t.index_ms
    );
    println!(
        "units {} | {} layers | {} fills, {} strokes ({} points, {} curve pieces), {} texts ({} glyphs, {} shapes) | {} sources",
        d.units,
        d.layers.len(),
        d.fills.len(),
        d.strokes.len(),
        d.strokes.points.len(),
        d.strokes.segs.len(),
        d.texts.len(),
        d.texts.glyphs.len(),
        d.texts.outlines.len(),
        d.sources.len()
    );
    let r = |r: etk_drawing::Rect| format!("{:.1},{:.1} → {:.1},{:.1}", r.min[0], r.min[1], r.max[0], r.max[1]);
    println!("bounds  {}", r(d.bounds));
    println!("content {}", r(d.content));
    match d.saved_view {
        Some(v) => println!("saved view {}", r(v)),
        None => println!("saved view: none usable"),
    }
    println!("islands: {}", d.clusters.len());
    for (i, c) in d.clusters.iter().take(6).enumerate() {
        println!("  {i}: {} items, {}", c.items, r(c.bounds));
    }
    let hidden = d.layers.iter().filter(|l| !l.visible_in_file()).count();
    println!("layers hidden in file: {hidden}");
    let rep = &d.report;
    if !rep.stand_ins.is_empty() {
        println!("drawn as stand-ins: {:?}", rep.stand_ins);
    }
    if rep.missing_xrefs > 0 {
        println!("missing xrefs: {}", rep.missing_xrefs);
    }
    if !rep.missing_images.is_empty() {
        println!("missing images: {}", rep.missing_images.len());
    }
    for f in &rep.missing_fonts {
        let why = if f.unreadable.is_some() { "can't be read" } else { "not found" };
        let instead = f.stand_in.as_deref().unwrap_or("a stand-in font");
        let texts = if f.texts == 1 { "text" } else { "texts" };
        println!("font {}: {why}, {} {texts} in {instead}", f.name, f.texts);
    }
    if !rep.other_skipped.is_empty() {
        println!("other skipped: {:?}", rep.other_skipped);
    }
    println!("not drawn yet: {} images, {} rays/xlines", rep.images, rep.infinite_lines);
    Ok(())
}

fn render(args: &[String]) -> anyhow::Result<()> {
    let (Some(input), Some(output)) = (args.first(), args.get(1)) else {
        bail!("usage: etk render <file.dwg> <out.png> [options]");
    };
    let mut view = "saved".to_string();
    let (mut w, mut h) = (1920u32, 1080u32);
    let mut style = CanvasStyle::DARK;
    let mut repeat = 1usize;
    let mut it = args[2..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--view" => view = it.next().context("--view needs a value")?.clone(),
            "--size" => {
                let v = it.next().context("--size needs WxH")?;
                let (a, b) = v.split_once('x').context("--size needs WxH")?;
                (w, h) = (a.parse()?, b.parse()?);
            }
            "--light" => style = CanvasStyle::LIGHT,
            "--wide-lines" => style.hairline = false,
            "--repeat" => repeat = it.next().context("--repeat needs N")?.parse()?,
            other => bail!("unknown option {other}"),
        }
    }
    let d = open(input)?;
    let rect = view_rect(&d, &view)?;
    let cam = Camera::fit(rect, w, h);
    let visible = file_visibility(&d);
    let mut best = f64::MAX;
    let mut img = Vec::new();
    for _ in 0..repeat.max(1) {
        let t = Instant::now();
        img = render_view(&d, &cam, &visible, &style);
        best = best.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!("open {:.0} ms | render {}x{} ({view}) {:.1} ms (best of {repeat})", d.timings.total_ms(), w, h, best);
    let file = std::fs::File::create(output).with_context(|| format!("could not write {output}"))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img)?;
    Ok(())
}

fn view_rect(d: &Drawing, view: &str) -> anyhow::Result<Rect> {
    Ok(match view {
        "saved" => d.initial_view(),
        "content" => d.content,
        "extents" => d.bounds,
        v if v.starts_with("cluster:") => d.clusters.get(v[8..].parse::<usize>()?).context("no such island")?.bounds,
        v if v.starts_with("rect:") => {
            let n: Vec<f64> = v[5..].split(',').map(str::parse).collect::<Result<_, _>>()?;
            let [x0, y0, x1, y1] = n[..] else { bail!("rect:x0,y0,x1,y1") };
            Rect::new([x0.min(x1), y0.min(y1)], [x0.max(x1), y0.max(y1)])
        }
        other => bail!("unknown view {other}"),
    })
}

/// Rooms in a view of the drawing, as a table, and optionally as an Excel sheet.
/// The office's item list in the workbook `file`, or why it can't be one.
fn item_list(file: &str) -> anyhow::Result<etk_rooms::items::ItemList> {
    let path = std::path::Path::new(file);
    let name = path.file_name().map_or_else(|| file.to_string(), |n| n.to_string_lossy().into_owned());
    etk_rooms::import::import_file(path).map_err(|e| anyhow::anyhow!(e.message(&name)))
}

/// What an import found, and what it couldn't read cleanly.
fn print_list(list: &etk_rooms::items::ItemList) {
    let [sections, headings, clauses, items] = list.counts();
    eprintln!(
        "item list from {}, sheet {}: {sections} sections, {headings} sub-headings, {clauses} clauses, {items} items",
        list.source, list.sheet
    );
    for issue in &list.issues {
        eprintln!("issue: {}", issue.text());
    }
}

fn items(args: &[String]) -> anyhow::Result<()> {
    let Some(file) = args.first() else { bail!("usage: etk items <bill.xlsx> [--json]") };
    let json = match args.get(1).map(String::as_str) {
        None => false,
        Some("--json") => true,
        Some(other) => bail!("unknown option {other}"),
    };
    let list = item_list(file)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }
    print_list(&list);
    for row in &list.rows {
        use etk_rooms::items::BillRow;
        // A row to a line: its first line of text is enough to know it by.
        let line = |text: &str| text.lines().next().unwrap_or_default().to_string();
        match row {
            BillRow::Section { number, title } => println!("section  {number:<8} {}", line(title)),
            BillRow::Heading { number, title } => println!("heading  {number:<8} {}", line(title)),
            BillRow::Clause { number, text } => println!("clause   {number:<8} {}", line(text)),
            BillRow::Item { number, text, unit, price } => {
                let price = price.map_or(String::new(), |p| format!(" @ {p}"));
                println!("item     {number:<8} {} [{unit}]{price}", line(text))
            }
        }
    }
    Ok(())
}

fn rooms(args: &[String]) -> anyhow::Result<()> {
    let Some(input) = args.first() else { bail!("usage: etk rooms <file.dwg> [options]") };
    let (mut view, mut unit, mut xlsx, mut setup, mut floor) = ("saved".to_string(), None, None, None, String::new());
    let (mut list, mut json) = (None, None);
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--view" => view = it.next().context("--view needs a value")?.clone(),
            "--unit" => {
                unit = Some(match it.next().context("--unit needs m, cm or mm")?.as_str() {
                    "m" => 1.0,
                    "cm" => 0.01,
                    "mm" => 0.001,
                    other => bail!("unknown unit {other}"),
                })
            }
            "--xlsx" => xlsx = Some(it.next().context("--xlsx needs a file")?.clone()),
            "--json" => json = Some(it.next().context("--json needs a file")?.clone()),
            "--floor" => floor = it.next().context("--floor needs a name")?.clone(),
            "--items" => list = Some(item_list(it.next().context("--items needs a workbook")?)?),
            "--setup" => {
                let file = it.next().context("--setup needs a file")?;
                setup = Some(etk_rooms::boq::Setup::read(std::path::Path::new(file)).context(file.clone())?);
            }
            other => bail!("unknown option {other}"),
        }
    }
    // That workbook's list instead of the setup's; alone, it is a bill with
    // nothing measured.
    if let Some(list) = list {
        print_list(&list);
        setup.get_or_insert_with(etk_rooms::boq::Setup::default).item_list = Some(std::sync::Arc::new(list));
    }
    let d = open(input)?;
    let chosen = setup.as_ref().and_then(|s| s.names_layer.as_deref());
    let area = view_rect(&d, &view)?;
    let (mut plan, names) = etk_rooms::plan_named(&d, area, chosen, usize::MAX);
    let drawn = plan.labels.len();
    let layer = |l: &usize| d.layers[*l].name.as_str();
    match &names {
        etk_rooms::Names::Named(l) => {
            println!("room names from {}", l.iter().map(layer).collect::<Vec<_>>().join(", "))
        }
        etk_rooms::Names::Guessed(l) => println!("room names from {} (guessed)", layer(l)),
        etk_rooms::Names::Chosen(Some(l)) => println!("room names from {} (chosen)", layer(l)),
        etk_rooms::Names::Chosen(None) => println!("room names: no layer {:?} in this drawing", chosen.unwrap_or("")),
        etk_rooms::Names::NotFound => println!("room names: none found"),
    }
    let t = Instant::now();
    let (unit_m, mut found) = match unit {
        Some(u) => (u, etk_rooms::find(&plan, &etk_rooms::Settings::new(u))),
        None => match etk_rooms::guess_unit(&plan) {
            Some(guess) => guess,
            // Rooms only the setup closes: the drawing's own unit, as the viewer does.
            None if setup.as_ref().is_some_and(|s| s.changes_plan()) => {
                let u = etk_rooms::insunits_m(d.units).context("no rooms found in any unit; try --unit")?;
                (u, etk_rooms::Found::default())
            }
            None => bail!("no rooms found in any unit; try --unit"),
        },
    };
    if let Some(setup) = setup.as_ref().filter(|s| s.changes_plan()) {
        plan = setup.apply(&plan, unit_m, area);
        found = etk_rooms::find(&plan, &etk_rooms::Settings::new(unit_m));
    }
    // Titles and notes beside the plan aren't rooms to list or export.
    found.open_tags = etk_rooms::open_to_list(&found.open_tags, &plan, drawn, &names, &d);
    println!(
        "{} lines, {} tag lines | unit {unit_m} m | {} rooms, {:.2} m² | {} openings closed | {:.0} ms",
        plan.lines.len(),
        plan.labels.len(),
        found.rooms.len(),
        found.total_m2(),
        found.closures.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    for r in &found.rooms {
        let kind = setup.as_ref().and_then(|s| s.type_of(r)).map_or("", |t| t.name.as_str());
        println!(
            "{:>10.2} m²  {:>8.2} m  {:>8.2} m walls  {:<10} {} {}",
            r.area_m2, r.perimeter_m, r.wall_m, r.number, r.name, kind
        );
    }
    if found.crowded {
        println!("stopped: wall lines packed like hatching; only outlines from --setup are rooms");
    }
    if !found.untagged.is_empty() {
        let list: Vec<String> = found.untagged.iter().map(|s| format!("{:.2}", s.area_m2)).collect();
        println!("untagged spaces (m²): {}", list.join(", "));
    }
    if !found.open_tags.is_empty() {
        let list: Vec<&str> = found.open_tags.iter().map(|&i| plan.labels[i].text.as_str()).collect();
        println!("tags not in an enclosed space: {}", list.join(" | "));
    }
    // The spots where the rooms rest on a guess, each by the middle of its line.
    for (kind, what) in [
        (etk_rooms::DoubtKind::NoDoor, "closed with no door drawn, a space on each side"),
        (etk_rooms::DoubtKind::DoorOpen, "a door at a wall, not closed"),
        (etk_rooms::DoubtKind::Shared, "two room numbers in one space"),
    ] {
        let at: Vec<String> = found
            .doubts
            .iter()
            .filter(|d| d.kind == kind)
            .map(|d| format!("{:.2},{:.2}", (d.at[0][0] + d.at[1][0]) / 2.0, (d.at[0][1] + d.at[1][1]) / 2.0))
            .collect();
        if !at.is_empty() {
            println!("to look at, {what} ({}): {}", at.len(), at.join(" | "));
        }
    }
    // The rooms as data, for checking them against another measure: where
    // each tag is written, each outline, and the layers the walls came from.
    if let Some(out) = &json {
        let layers: Vec<&str> =
            d.layers.iter().map(|l| l.name.as_str()).filter(|n| etk_rooms::is_boundary_layer(n)).collect();
        let rooms: Vec<_> = found
            .rooms
            .iter()
            .map(|r| {
                serde_json::json!({
                    "number": r.number, "name": r.name, "area_m2": r.area_m2, "perimeter_m": r.perimeter_m,
                    "tags": r.labels.iter().map(|&i| plan.labels[i].at).collect::<Vec<_>>(),
                    "outline": r.outline,
                })
            })
            .collect();
        let untagged: Vec<_> =
            found.untagged.iter().map(|s| serde_json::json!({ "area_m2": s.area_m2, "outline": s.outline })).collect();
        let open: Vec<_> = found
            .open_tags
            .iter()
            .map(|&i| serde_json::json!({ "text": plan.labels[i].text, "at": plan.labels[i].at }))
            .collect();
        // Door swings as read: the hinge, the arc's two ends, and which end the leaf is drawn at.
        let swings: Vec<_> = plan
            .swings
            .iter()
            .map(|s| serde_json::json!({ "hinge": s.hinge, "ends": s.ends, "leaf": s.leaf }))
            .collect();
        let doubts: Vec<_> = found
            .doubts
            .iter()
            .map(|d| {
                let kind = match d.kind {
                    etk_rooms::DoubtKind::NoDoor => "no_door",
                    etk_rooms::DoubtKind::DoorOpen => "door_open",
                    etk_rooms::DoubtKind::Shared => "shared",
                };
                serde_json::json!({ "kind": kind, "at": d.at })
            })
            .collect();
        let all = serde_json::json!({
            "view": [area.min[0], area.min[1], area.max[0], area.max[1]], "unit_m": unit_m, "wall_layers": layers,
            "rooms": rooms, "untagged": untagged, "open_tags": open, "closures": found.closures, "swings": swings,
            "doubts": doubts,
        });
        std::fs::write(out, serde_json::to_string(&all)?).with_context(|| format!("could not write {out}"))?;
    }
    // Two copies of one floor in view count its rooms twice.
    let tags = setup.as_ref().map_or(&[][..], |s| &s.tags);
    let repeats = etk_rooms::repeats::repeated_numbers(&found, &plan.labels, tags);
    if !repeats.is_empty() {
        println!("warning: {}; is another copy of the floor in view?", etk_rooms::repeats::repeats_text(&repeats));
    }
    if let Some(setup) = &setup {
        let take = etk_rooms::boq::take_off(&found, setup);
        println!("bill of quantities:");
        for l in &take.lines {
            println!("{:>12.2} {:<3} {}", l.quantity, l.unit, l.item);
        }
        let list = setup.item_list.as_deref();
        for check in take.checks(list) {
            eprintln!("check: {}", check.text(&take, list));
        }
        if !take.untyped.is_empty() {
            println!("rooms without a type: {}", take.untyped_rooms(&found).join(", "));
        }
    }
    if let Some(out) = xlsx {
        let name = d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let path = std::path::Path::new(&out);
        match &setup {
            // The bill, without a date, so the same drawing always gives
            // the same file. What was typed in a bill of the app's already
            // there is kept, as the app keeps it; no copy is made of it.
            Some(setup) => {
                use etk_rooms::previous::{Kept, OldBill};
                let area = [area.min[0], area.min[1], area.max[0], area.max[1]];
                let options = etk_rooms::bill::Options {
                    source: &name,
                    floor: &floor,
                    repeats: &repeats,
                    area: Some(area),
                    ..Default::default()
                };
                let mut previous = etk_rooms::bill::Previous::default();
                if let Ok(bytes) = std::fs::read(path)
                    && let Ok(mut book) = etk_rooms::xlsx_read::open(&bytes)
                    && let Ok(Some(old)) = OldBill::read(&mut book)
                {
                    let (typed, kept) = old.kept_for(&name, Some(area));
                    previous = typed;
                    match kept {
                        Kept::All => {}
                        Kept::NotQuantities => {
                            eprintln!("old file: for another part of the drawing; its typed quantities were not kept")
                        }
                        Kept::Nothing { drawing } => {
                            eprintln!("old file: exported from another drawing ({drawing}); nothing was kept")
                        }
                    }
                }
                let carried = etk_rooms::xlsx::write_bill(&found, &plan.labels, setup, &previous, &options, path)?;
                if carried.prices + carried.quantities > 0 {
                    println!(
                        "kept from the old file: {} prices, {} typed quantities",
                        carried.prices, carried.quantities
                    );
                }
                for (item, typed) in &carried.replaced {
                    eprintln!("old file: {item} is measured now; its typed quantity ({typed}) was replaced");
                }
                if !carried.unmatched.is_empty() {
                    eprintln!("old file: typed rows that match no row now, not kept: {}", carried.unmatched.join(", "));
                }
            }
            None => etk_rooms::xlsx::write(&found, &plan.labels, &repeats, &name, path)?,
        }
        println!("wrote {out}");
    }
    Ok(())
}
