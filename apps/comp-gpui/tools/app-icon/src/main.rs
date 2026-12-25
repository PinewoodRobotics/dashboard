//! Renders `packaging/icon.svg` into `packaging/macos/AppIcon.icns` (with macOS's `iconutil`)
//! and `packaging/windows/comp-gpui.ico`.

use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use resvg::{tiny_skia, usvg};

const MAC_SIZES: [(u32, &str); 10] = [
    (16, "16x16"),
    (32, "16x16@2x"),
    (32, "32x32"),
    (64, "32x32@2x"),
    (128, "128x128"),
    (256, "128x128@2x"),
    (256, "256x256"),
    (512, "256x256@2x"),
    (512, "512x512"),
    (1024, "512x512@2x"),
];
const WINDOWS_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
/// Windows icons fill more of their square than macOS's, which leave a margin around the plate.
const WINDOWS_CROP: (f32, f32) = (88.0, 848.0);

fn main() -> Result<()> {
    let packaging = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging");
    let svg = fs::read(packaging.join("icon.svg")).context("reading icon.svg")?;
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())?;

    let iconset = std::env::temp_dir().join(format!("AppIcon-{}.iconset", std::process::id()));
    fs::create_dir_all(&iconset)?;
    for (size, name) in MAC_SIZES {
        fs::write(
            iconset.join(format!("icon_{name}.png")),
            render(&tree, size, (0.0, 1024.0))?,
        )?;
    }
    fs::create_dir_all(packaging.join("macos"))?;
    let status = Command::new("iconutil")
        .args(["-c", "icns", "-o"])
        .arg(packaging.join("macos/AppIcon.icns"))
        .arg(&iconset)
        .status()
        .context("running iconutil")?;
    fs::remove_dir_all(&iconset)?;
    if !status.success() {
        bail!("iconutil failed: {status}");
    }

    let pngs = WINDOWS_SIZES
        .iter()
        .map(|&size| Ok((size, render(&tree, size, WINDOWS_CROP)?)))
        .collect::<Result<Vec<_>>>()?;
    fs::create_dir_all(packaging.join("windows"))?;
    fs::write(packaging.join("windows/comp-gpui.ico"), ico(&pngs))?;
    Ok(())
}

fn render(tree: &usvg::Tree, size: u32, (origin, side): (f32, f32)) -> Result<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).context("pixmap")?;
    let scale = size as f32 / side;
    let transform = tiny_skia::Transform::from_scale(scale, scale).pre_translate(-origin, -origin);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(pixmap.encode_png()?)
}

fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}
