//! Runtime HLSL compilation through the system Direct3D compiler component.

use std::ffi::CString;
use std::fmt;

use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCOMPILE_WARNINGS_ARE_ERRORS,
    D3DCompile,
};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, ID3DInclude};
use windows::core::PCSTR;

const CANDLE_SHADER_SOURCE: &str = include_str!("candle.hlsl");
const SPRITE_SHADER_SOURCE: &str = include_str!("sprite.hlsl");

/// Shader compiler flags used for both debug and release builds: strict, fully optimized and
/// warnings treated as errors. Keeping one flag set makes the release compile path identical to
/// the path exercised by tests.
const COMPILE_FLAGS: u32 =
    D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_WARNINGS_ARE_ERRORS;

/// Errors returned when HLSL compilation fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShaderError {
    entry: &'static str,
    message: String,
}

impl ShaderError {
    /// Shader entry point that failed to compile.
    pub fn entry(&self) -> &'static str {
        self.entry
    }

    /// Compiler diagnostics.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ShaderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "shader '{}': {}", self.entry, self.message)
    }
}

impl std::error::Error for ShaderError {}

/// Bytecode for the six shaders that make up the M0 spike pipeline.
pub(crate) struct ShaderSet {
    pub candle_vs: Vec<u8>,
    pub candle_ps: Vec<u8>,
    pub grid_vs: Vec<u8>,
    pub grid_ps: Vec<u8>,
    pub text_vs: Vec<u8>,
    pub text_ps: Vec<u8>,
}

impl ShaderSet {
    pub fn total_bytes(&self) -> usize {
        self.candle_vs.len()
            + self.candle_ps.len()
            + self.grid_vs.len()
            + self.grid_ps.len()
            + self.text_vs.len()
            + self.text_ps.len()
    }
}

/// Bytecode for the generic 2D sprite pipeline shared by every [`crate::D3d11Backend`] batch.
pub(crate) struct SpriteShaders {
    pub vs: Vec<u8>,
    pub ps: Vec<u8>,
}

impl SpriteShaders {
    pub fn total_bytes(&self) -> usize {
        self.vs.len() + self.ps.len()
    }
}

/// Compiles the embedded HLSL source for all spike entry points.
pub(crate) fn compile_all() -> Result<ShaderSet, ShaderError> {
    Ok(ShaderSet {
        candle_vs: compile("candle.hlsl", CANDLE_SHADER_SOURCE, "CandleVS", "vs_5_0")?,
        candle_ps: compile("candle.hlsl", CANDLE_SHADER_SOURCE, "CandlePS", "ps_5_0")?,
        grid_vs: compile("candle.hlsl", CANDLE_SHADER_SOURCE, "GridVS", "vs_5_0")?,
        grid_ps: compile("candle.hlsl", CANDLE_SHADER_SOURCE, "GridPS", "ps_5_0")?,
        text_vs: compile("candle.hlsl", CANDLE_SHADER_SOURCE, "TextVS", "vs_5_0")?,
        text_ps: compile("candle.hlsl", CANDLE_SHADER_SOURCE, "TextPS", "ps_5_0")?,
    })
}

/// Compiles the embedded HLSL source for the generic 2D sprite pipeline.
pub(crate) fn compile_sprite() -> Result<SpriteShaders, ShaderError> {
    Ok(SpriteShaders {
        vs: compile("sprite.hlsl", SPRITE_SHADER_SOURCE, "SpriteVS", "vs_5_0")?,
        ps: compile("sprite.hlsl", SPRITE_SHADER_SOURCE, "SpritePS", "ps_5_0")?,
    })
}

fn compile(
    source_name: &'static str,
    source: &'static str,
    entry: &'static str,
    target: &str,
) -> Result<Vec<u8>, ShaderError> {
    let entry_c = CString::new(entry).map_err(|_| ShaderError {
        entry,
        message: "entry point contains a NUL byte".to_owned(),
    })?;
    let target_c = CString::new(target).map_err(|_| ShaderError {
        entry,
        message: "profile contains a NUL byte".to_owned(),
    })?;
    let source_name_c = CString::new(source_name).map_err(|_| ShaderError {
        entry,
        message: "source name contains a NUL byte".to_owned(),
    })?;

    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let no_include: Option<&ID3DInclude> = None;
    // SAFETY: The source slice and all C strings are alive for the duration of the call; the two
    // out-pointers reference stack Options initialized to None and receive owned COM blobs.
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR(source_name_c.as_ptr().cast()),
            None,
            no_include,
            PCSTR(entry_c.as_ptr().cast()),
            PCSTR(target_c.as_ptr().cast()),
            COMPILE_FLAGS,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(error) = result {
        let diagnostics = errors
            .as_ref()
            .map(blob_text)
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| error.to_string());
        return Err(ShaderError {
            entry,
            message: format!("{diagnostics} ({error})"),
        });
    }
    let Some(code) = code else {
        return Err(ShaderError {
            entry,
            message: "D3DCompile succeeded without producing bytecode".to_owned(),
        });
    };
    Ok(blob_bytes(&code))
}

fn blob_bytes(blob: &ID3DBlob) -> Vec<u8> {
    // SAFETY: D3DBlob exposes a valid buffer of GetBufferSize bytes for the lifetime of the blob.
    unsafe {
        let pointer = blob.GetBufferPointer();
        let length = blob.GetBufferSize();
        if pointer.is_null() || length == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(pointer.cast::<u8>(), length).to_vec()
        }
    }
}

fn blob_text(blob: &ID3DBlob) -> String {
    String::from_utf8_lossy(&blob_bytes(blob))
        .trim_end_matches('\0')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_all_shaders_with_strict_optimized_flags() {
        let shaders = compile_all().expect("embedded candle HLSL compiles");
        assert!(shaders.candle_vs.len() > 100);
        assert!(shaders.candle_ps.len() > 50);
        assert!(shaders.grid_vs.len() > 50);
        assert!(shaders.grid_ps.len() > 50);
        assert!(shaders.text_vs.len() > 50);
        assert!(shaders.text_ps.len() > 50);
        assert!(shaders.total_bytes() > 600);
    }

    #[test]
    fn compiles_generic_sprite_shaders_with_strict_optimized_flags() {
        let shaders = compile_sprite().expect("embedded sprite HLSL compiles");
        assert!(
            shaders.vs.len() > 100,
            "vs bytecode {} bytes",
            shaders.vs.len()
        );
        assert!(
            shaders.ps.len() > 100,
            "ps bytecode {} bytes",
            shaders.ps.len()
        );
        assert!(shaders.total_bytes() > 400);
        // SM 5.0 bytecode starts with the DXBC container magic.
        assert_eq!(&shaders.vs[..4], b"DXBC");
        assert_eq!(&shaders.ps[..4], b"DXBC");
    }

    #[test]
    fn unknown_entry_point_reports_compiler_error() {
        let error = compile(
            "sprite.hlsl",
            SPRITE_SHADER_SOURCE,
            "MissingEntry",
            "vs_5_0",
        )
        .expect_err("missing entry point must fail");
        assert_eq!(error.entry(), "MissingEntry");
        assert!(!error.message().is_empty());
        assert!(error.to_string().contains("MissingEntry"));
    }
}
