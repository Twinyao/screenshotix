pub const CORNER: &[u8] = include_bytes!("shaders/corner.dxbc");
pub const JOIN: &[u8] = include_bytes!("shaders/join.dxbc");
pub const SHRINK: &[u8] = include_bytes!("shaders/shrink.dxbc");
pub const LUMA: &[u8] = include_bytes!("shaders/luma.dxbc");
pub const CHROMA: &[u8] = include_bytes!("shaders/chroma.dxbc");
pub const DESK: &[u8] = include_bytes!("shaders/desk.dxbc");

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use windows::Win32::Graphics::Direct3D::Fxc::{
        D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3,
        D3DCOMPILE_WARNINGS_ARE_ERRORS, D3DCompile,
    };
    use windows::Win32::Graphics::Direct3D::ID3DBlob;
    use windows_core::PCSTR;

    use super::*;

    const FOLDER: &str = "src/recording/compose/shaders";
    const COMPOSE: &str = concat!(
        include_str!("shaders/curve.hlsl"),
        include_str!("shaders/compose.hlsl")
    );
    const PAINT: &str = concat!(
        include_str!("shaders/curve.hlsl"),
        include_str!("shaders/desk.hlsl")
    );
    const VERTEX: &str = "vs_5_0";
    const PIXEL: &str = "ps_5_0";
    const ALL: [(&str, &str, &str, &[u8]); 6] = [
        ("corner", VERTEX, COMPOSE, CORNER),
        ("join", PIXEL, COMPOSE, JOIN),
        ("shrink", PIXEL, COMPOSE, SHRINK),
        ("luma", PIXEL, COMPOSE, LUMA),
        ("chroma", PIXEL, COMPOSE, CHROMA),
        ("desk", PIXEL, PAINT, DESK),
    ];

    fn compiled(source: &str, name: &str, profile: &str) -> Vec<u8> {
        let [name, profile] = [name, profile].map(|text| format!("{text}\0"));
        let (mut code, mut complaints) = (None, None);
        let result = unsafe {
            D3DCompile(
                source.as_ptr().cast(),
                source.len(),
                None,
                None,
                None,
                PCSTR(name.as_ptr()),
                PCSTR(profile.as_ptr()),
                D3DCOMPILE_ENABLE_STRICTNESS
                    | D3DCOMPILE_WARNINGS_ARE_ERRORS
                    | D3DCOMPILE_OPTIMIZATION_LEVEL3,
                0,
                &raw mut code,
                Some(&raw mut complaints),
            )
        };
        let text = complaints.map(|blob| String::from_utf8(bytes_of(&blob)).unwrap());
        assert!(result.is_ok(), "{name}: {text:?}");
        bytes_of(&code.unwrap())
    }

    fn bytes_of(blob: &ID3DBlob) -> Vec<u8> {
        unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
            .to_vec()
    }

    #[test]
    fn stored_bytecode_comes_from_the_stored_source() {
        for (name, profile, source, code) in ALL {
            assert!(compiled(source, name, profile) == code, "{name}");
        }
    }

    #[test]
    #[ignore = "writes the bytecode after a change of the shaders"]
    fn write_the_bytecode() {
        for (name, profile, source, _) in ALL {
            let file = Path::new(FOLDER).join(name).with_extension("dxbc");
            fs::write(file, compiled(source, name, profile)).unwrap();
        }
    }
}
