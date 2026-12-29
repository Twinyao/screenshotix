use std::path::Path;
use std::process::Command;
use std::{env, fs, io};

const ICON: &str = "assets/screenshotix.ico";
const MANIFEST: &str = "app.manifest";
const ADMINISTRATOR_LEVEL: &str = "requireAdministrator";
const USUAL_LEVEL: &str = "asInvoker";
const TYPE_ICON: u16 = 3;
const TYPE_ICON_GROUP: u16 = 14;
const TYPE_VERSION: u16 = 16;
const TYPE_MANIFEST: u16 = 24;
const NAME: &str = "Screenshotix";
const VERSION_SIGNATURE: u32 = 0xFEEF_04BD;
const VERSION_STRUCTURE: u32 = 0x0001_0000;
const VERSION_FLAGS_MASK: u32 = 0x3F;
const SYSTEM_WINDOWS: u32 = 0x0004_0004;
const KIND_PROGRAM: u32 = 1;
const TRANSLATION: [u16; 2] = [0x0409, 0x04B0];
const LANGUAGE_NEUTRAL: u16 = 0;
const RESOURCE_HEADER: u32 = 32;
const RESOURCE_MEMORY_FLAGS: u16 = 0x1030;
const LINKER_ARGUMENTS: [&str; 7] = [
    "--dependent-load-flag=0x800",
    "--delayload=opengl32.dll",
    "--delayload=mf.dll",
    "--delayload=mfplat.dll",
    "--delayload=mfreadwrite.dll",
    "--wrap=LoadLibraryExA",
    "--wrap=LoadLibraryExW",
];
const OPENGL_FUNCTIONS: &str = "LIBRARY opengl32.dll
EXPORTS
wglCreateContext
wglDeleteContext
wglGetCurrentContext
wglGetCurrentDC
wglGetProcAddress
wglMakeCurrent
wglShareLists
";
const ICON_HEADER: usize = 6;
const ICON_ENTRY: usize = 16;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-changed={MANIFEST}");
    let icon = fs::read(ICON)?;
    let count = usize::from(u16::from_le_bytes([icon[4], icon[5]]));
    let entries = &icon[ICON_HEADER..ICON_HEADER + count * ICON_ENTRY];

    let mut resources = resource(0, 0, &[]);
    let mut group = icon[..ICON_HEADER].to_vec();
    for (id, entry) in (1_u16..).zip(entries.as_chunks::<ICON_ENTRY>().0) {
        let words = entry.as_chunks::<4>().0;
        let [size, offset] = [words[2], words[3]].map(|word| u32::from_le_bytes(word) as usize);
        resources.extend(resource(TYPE_ICON, id, &icon[offset..offset + size]));
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    resources.extend(resource(TYPE_ICON_GROUP, 1, &group));
    resources.extend(resource(TYPE_MANIFEST, 1, manifest()?.as_bytes()));
    resources.extend(resource(TYPE_VERSION, 1, &version_details()));

    let folder = env::var("OUT_DIR").map_err(io::Error::other)?;
    let file = Path::new(&folder).join("screenshotix.res");
    fs::write(&file, resources)?;
    println!("cargo:rustc-link-arg-bins={}", file.display());
    for argument in LINKER_ARGUMENTS {
        println!("cargo:rustc-link-arg-bins={argument}");
    }
    println!("cargo:rustc-link-search=native={folder}");
    write_opengl_library(Path::new(&folder))
}

fn write_opengl_library(folder: &Path) -> io::Result<()> {
    let functions = folder.join("opengl32.def");
    fs::write(&functions, OPENGL_FUNCTIONS)?;
    let status = Command::new("dlltool")
        .args(["-m", "i386:x86-64", "-d"])
        .arg(&functions)
        .arg("-l")
        .arg(folder.join("libopengl32.a"))
        .status()?;
    if status.success() {
        return Ok(());
    }
    Err(io::Error::other(status.to_string()))
}

fn manifest() -> io::Result<String> {
    let manifest = fs::read_to_string(MANIFEST)?;
    let is_release = env::var("PROFILE").is_ok_and(|profile| profile == "release");
    if is_release {
        return Ok(manifest);
    }
    Ok(manifest.replace(ADMINISTRATOR_LEVEL, USUAL_LEVEL))
}

fn version_details() -> Vec<u8> {
    let version = env!("CARGO_PKG_VERSION");
    let mut numbers = version.split('.').map(|part| part.parse().unwrap_or(0));
    let mut next = || numbers.next().unwrap_or(0_u32);
    let (high, low) = ((next() << 16) | next(), next() << 16);
    let fixed = [
        VERSION_SIGNATURE,
        VERSION_STRUCTURE,
        high,
        low,
        high,
        low,
        VERSION_FLAGS_MASK,
        0,
        SYSTEM_WINDOWS,
        KIND_PROGRAM,
        0,
        0,
        0,
    ];
    let texts = [
        ("FileDescription", NAME),
        ("ProductName", NAME),
        ("FileVersion", version),
        ("ProductVersion", version),
    ]
    .map(|(key, value)| {
        let units = value.encode_utf16().count() as u16 + 1;
        block(key, &wide(value), units, true, &[])
    });
    let language = TRANSLATION.map(|part| format!("{part:04X}")).concat();
    let table = block(&language, &[], 0, true, &texts);
    let translation = TRANSLATION.map(u16::to_le_bytes).concat();
    let translation = block("Translation", &translation, 4, false, &[]);
    let fixed = fixed.map(u32::to_le_bytes).concat();
    block(
        "VS_VERSION_INFO",
        &fixed,
        fixed.len() as u16,
        false,
        &[
            block("StringFileInfo", &[], 0, true, &[table]),
            block("VarFileInfo", &[], 0, true, &[translation]),
        ],
    )
}

fn block(key: &str, value: &[u8], length: u16, is_text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = [0, length, u16::from(is_text)]
        .map(u16::to_le_bytes)
        .concat();
    for part in [&wide(key), value]
        .into_iter()
        .chain(children.iter().map(Vec::as_slice))
    {
        bytes.extend(part);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    let size = bytes.len() as u16;
    bytes[..2].copy_from_slice(&size.to_le_bytes());
    bytes
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn resource(kind: u16, id: u16, data: &[u8]) -> Vec<u8> {
    let mut bytes = (data.len() as u32).to_le_bytes().to_vec();
    bytes.extend(RESOURCE_HEADER.to_le_bytes());
    bytes.extend([0xFFFF, kind, 0xFFFF, id].map(u16::to_le_bytes).concat());
    bytes.extend(0_u32.to_le_bytes());
    let flags = if kind == 0 { 0 } else { RESOURCE_MEMORY_FLAGS };
    bytes.extend([flags, LANGUAGE_NEUTRAL].map(u16::to_le_bytes).concat());
    bytes.extend([0_u32, 0].map(u32::to_le_bytes).concat());
    bytes.extend(data);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}
