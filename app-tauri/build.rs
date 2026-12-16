//! 构建脚本：
//! 1. 如果 `icons/icon.ico` 不存在（仓库不带二进制），用纯 Rust 生成一个 256×256 的
//!    纯色占位图标，保证 `cargo run` / 本地打包不会因为缺 .ico 失败；CI 里
//!    `packaging/make-icons.py` 会用 Pillow 从 icon.png 生成正式图标并覆盖它。
//! 2. 如果 `brain-runtime/` 不存在，建一个空目录，让资源路径校验通过
//!    （真正的 brain 运行时由 `packaging/stage-brain.ps1` 填充）。

use std::fs;
use std::io::Write;
use std::path::Path;

const SIDE: usize = 256;
/// 品牌蓝 #2f6fde 的 BGRA 字节序。
const BGRA: [u8; 4] = [0xde, 0x6f, 0x2f, 0xff];

fn write_placeholder_ico(path: &Path) -> std::io::Result<()> {
    let pixels_len = SIDE * SIDE * 4;
    let mask_len = SIDE * SIDE / 8;
    let mut dib = Vec::with_capacity(40 + pixels_len + mask_len);
    // BITMAPINFOHEADER
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(SIDE as i32).to_le_bytes());
    dib.extend_from_slice(&((SIDE * 2) as i32).to_le_bytes()); // XOR + AND 两倍高
    dib.extend_from_slice(&1u16.to_le_bytes()); // planes
    dib.extend_from_slice(&32u16.to_le_bytes()); // bpp
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&((pixels_len + mask_len) as u32).to_le_bytes());
    dib.extend_from_slice(&[0u8; 16]); // compression/size/ppm/clrUsed/clrImportant
    for _ in 0..SIDE * SIDE {
        dib.extend_from_slice(&BGRA);
    }
    dib.extend_from_slice(&vec![0u8; mask_len]);

    let mut out = Vec::with_capacity(22 + dib.len());
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // 1 = icon
    out.extend_from_slice(&1u16.to_le_bytes()); // 1 image
    // ICONDIRENTRY（宽高写 0 表示 256）
    out.push(0);
    out.push(0);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&(dib.len() as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // offset
    out.extend_from_slice(&dib);

    let mut f = fs::File::create(path)?;
    f.write_all(&out)
}

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ico = manifest.join("icons").join("icon.ico");
    if !ico.exists() {
        if let Some(parent) = ico.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(e) = write_placeholder_ico(&ico) {
            println!("cargo:warning=生成占位 icons/icon.ico 失败：{e}");
        }
    }
    let runtime = manifest.join("brain-runtime");
    if !runtime.exists() {
        let _ = fs::create_dir_all(runtime.join("python"));
    }
    println!("cargo:rerun-if-changed=icons/icon.png");
    println!("cargo:rerun-if-changed=brain-runtime");
    tauri_build::build()
}
