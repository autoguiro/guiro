//! OCR on a saved window picture, for measuring changes to the reader
//! (batch 07 question, owner's target: 95 % of labels).
//!
//!     cargo run --release -p guiro-vision --example ocr_eval -- <png> [<label>=x,y,w,h ...]
//!
//! Prints every line the vision rung reads (detected lines, then the key
//! boxes read without detection). With `label=x,y,w,h` arguments (picture
//! coordinates) it also says, for each, whether an element of the map whose
//! centre lies in that box reads `label` (as `scripts/vision-compare.py`
//! compares: case and `&` ignored, spaces collapsed), and the share read.

use std::fs::File;
use std::process::ExitCode;

use guiro_core::{Bounds, Image};
use guiro_vision::{Ocr, TextLine, TextReader, arrange, boxes, unread_boxes};

fn load(path: &str) -> Image {
    let decoder = png::Decoder::new(std::io::BufReader::new(File::open(path).expect("open png")));
    let mut reader = decoder.read_info().expect("png header");
    let mut buf = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut buf).expect("png frame");
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        other => panic!("unsupported PNG colour type {other:?}"),
    };
    Image::new(info.width, info.height, rgba).expect("image")
}

fn norm(text: &str) -> String {
    text.replace('&', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn parse_truth(arg: &str) -> (String, Bounds) {
    let (label, rect) = arg.rsplit_once('=').expect("label=x,y,w,h");
    let n: Vec<i32> = rect
        .split(',')
        .map(|v| v.parse().expect("number"))
        .collect();
    (
        label.to_owned(),
        Bounds {
            x: n[0],
            y: n[1],
            w: n[2],
            h: n[3],
        },
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.first() else {
        eprintln!("usage: ocr_eval <png> [label=x,y,w,h ...]");
        return ExitCode::from(2);
    };
    let image = load(path);
    let ocr = Ocr::new();
    let mut lines: Vec<TextLine> = ocr.read(&image).expect("read");
    let (rects, background) = boxes(&image);
    let unread = unread_boxes(&image, &rects, &lines);
    if std::env::var_os("OCR_EVAL_RECTS").is_some() {
        println!("background {background:?}");
        for r in &rects {
            println!(
                "rect {},{} {}x{} fill {:?}",
                r.rect.x, r.rect.y, r.rect.w, r.rect.h, r.fill
            );
        }
    }
    let regions = ocr.read_regions(&image, &unread).expect("regions");
    for (rect, line) in unread.iter().zip(&regions) {
        println!(
            "region {},{} {}x{} -> {:?}",
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            line.as_ref().map(|l| &l.text)
        );
    }
    lines.extend(regions.into_iter().flatten());
    for line in &lines {
        println!(
            "line {:?} at {},{} {}x{}",
            line.text, line.rect.x, line.rect.y, line.rect.w, line.rect.h
        );
    }
    // `@file`: one `label=x,y,w,h` per line (labels may hold spaces).
    let layout = arrange(&rects, background, &lines);
    let truth: Vec<(String, Bounds)> = args[1..]
        .iter()
        .flat_map(|arg| match arg.strip_prefix('@') {
            Some(file) => std::fs::read_to_string(file)
                .expect("truth file")
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(str::to_owned)
                .collect(),
            None => vec![arg.clone()],
        })
        .map(|arg| parse_truth(&arg))
        .collect();
    if truth.is_empty() {
        return ExitCode::SUCCESS;
    }
    let mut read = 0;
    for (label, rect) in &truth {
        let found: Vec<&str> = layout
            .elements
            .iter()
            .filter(|element| {
                let cx = element.rect.x + element.rect.w / 2;
                let cy = element.rect.y + element.rect.h / 2;
                cx >= rect.x && cx < rect.x + rect.w && cy >= rect.y && cy < rect.y + rect.h
            })
            .filter_map(|element| element.name.as_deref())
            .collect();
        let ok = found.iter().any(|text| norm(text) == norm(label));
        read += usize::from(ok);
        println!("{} {label:?}: {found:?}", if ok { "yes" } else { "NO " });
    }
    println!(
        "labels read {read}/{} ({:.0}%)",
        truth.len(),
        100.0 * read as f64 / truth.len() as f64
    );
    ExitCode::SUCCESS
}
