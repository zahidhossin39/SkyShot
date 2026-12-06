//! Draws the mouse pointer into captured frames. DXGI Desktop Duplication leaves it out and
//! hands over its shape and position instead; one textured quad per frame on the GPU, with a
//! second "invert" pass for pointers that XOR the screen (the text I-beam).

use super::{ShapeKind, cursor_image};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO, IDXGIOutputDuplication};
use windows::core::{Interface, PCSTR, Result, s};

const HLSL: &str = r"
cbuffer Rect : register(b0) { float4 rect; }  // left, top, right, bottom in clip space
Texture2D tex : register(t0);
SamplerState pt : register(s0);
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD; };
V vs(uint id : SV_VertexID) {
    float2 uv = float2(id & 1, id >> 1);
    V o;
    o.pos = float4(lerp(rect.x, rect.z, uv.x), lerp(rect.y, rect.w, uv.y), 0, 1);
    o.uv = uv;
    return o;
}
float4 ps(V i) : SV_Target { return tex.Sample(pt, i.uv); }
";

unsafe fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let bytes = |b: &ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec() };
    let (mut code, mut errors) = (None, None);
    let r = unsafe { D3DCompile(HLSL.as_ptr() as _, HLSL.len(), PCSTR::null(), None, None, entry, target, 0, 0, &mut code, Some(&mut errors)) };
    if let Err(e) = r {
        let msg = errors.map(|b| String::from_utf8_lossy(&bytes(&b)).into_owned()).unwrap_or_default();
        return Err(windows::core::Error::new(e.code(), msg));
    }
    Ok(bytes(&code.unwrap()))
}

struct Shape {
    width: u32,
    height: u32,
    color: ID3D11ShaderResourceView,
    invert: Option<ID3D11ShaderResourceView>,
}

pub struct CursorPass {
    device: ID3D11Device,
    lock: ID3D11Multithread,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    invert_blend: ID3D11BlendState,
    rect: ID3D11Buffer,
    shape: Option<Shape>,
    buf: Vec<u8>,
    /// Top-left of the shape, in monitor pixels.
    pos: (i32, i32),
    visible: bool,
}

impl CursorPass {
    pub unsafe fn new(device: &ID3D11Device) -> Result<Self> {
        unsafe {
            let (mut vs, mut ps, mut sampler, mut rect) = (None, None, None, None);
            device.CreateVertexShader(&compile(s!("vs"), s!("vs_4_0"))?, None, Some(&mut vs))?;
            device.CreatePixelShader(&compile(s!("ps"), s!("ps_4_0"))?, None, Some(&mut ps))?;
            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            device.CreateSamplerState(&sd, Some(&mut sampler))?;
            let blend = |src, dst| -> Result<ID3D11BlendState> {
                let mut d = D3D11_BLEND_DESC::default();
                d.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                    BlendEnable: true.into(),
                    SrcBlend: src,
                    DestBlend: dst,
                    BlendOp: D3D11_BLEND_OP_ADD,
                    SrcBlendAlpha: D3D11_BLEND_ZERO,
                    DestBlendAlpha: D3D11_BLEND_ONE,
                    BlendOpAlpha: D3D11_BLEND_OP_ADD,
                    RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
                };
                let mut s = None;
                device.CreateBlendState(&d, Some(&mut s))?;
                Ok(s.unwrap())
            };
            let bd = D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            device.CreateBuffer(&bd, None, Some(&mut rect))?;
            Ok(Self {
                device: device.clone(),
                lock: device.cast()?,
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                sampler: sampler.unwrap(),
                blend: blend(D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA)?,
                // src = white where inverted: white*(1-dst) + dst*(1-white) = 1-dst; black keeps dst.
                invert_blend: blend(D3D11_BLEND_INV_DEST_COLOR, D3D11_BLEND_INV_SRC_COLOR)?,
                rect: rect.unwrap(),
                shape: None,
                buf: Vec::new(),
                pos: (0, 0),
                visible: false,
            })
        }
    }

    /// Takes the pointer news from a frame (call before ReleaseFrame). True if the drawn
    /// pointer changed inside `area` (x, y, w, h).
    pub unsafe fn update(&mut self, dup: &IDXGIOutputDuplication, info: &DXGI_OUTDUPL_FRAME_INFO, area: (u32, u32, u32, u32)) -> bool {
        let before = self.rect_in(area);
        if info.PointerShapeBufferSize > 0 {
            // A broken shape only costs the pointer, never the recording.
            let _ = unsafe { self.load_shape(dup, info.PointerShapeBufferSize) };
        }
        if info.LastMouseUpdateTime != 0 {
            self.visible = info.PointerPosition.Visible.as_bool();
            self.pos = (info.PointerPosition.Position.x, info.PointerPosition.Position.y);
        }
        let after = self.rect_in(area);
        before != after || (info.PointerShapeBufferSize > 0 && after.is_some())
    }

    /// The pointer's rectangle relative to `area`, if any of it is visible there.
    fn rect_in(&self, (ax, ay, aw, ah): (u32, u32, u32, u32)) -> Option<(i32, i32, u32, u32)> {
        let s = self.shape.as_ref().filter(|_| self.visible)?;
        let (x, y) = (self.pos.0 - ax as i32, self.pos.1 - ay as i32);
        let inside = x < aw as i32 && y < ah as i32 && x + s.width as i32 > 0 && y + s.height as i32 > 0;
        inside.then_some((x, y, s.width, s.height))
    }

    unsafe fn load_shape(&mut self, dup: &IDXGIOutputDuplication, size: u32) -> Result<()> {
        unsafe {
            self.buf.resize(size as usize, 0);
            let (mut needed, mut info) = (0u32, DXGI_OUTDUPL_POINTER_SHAPE_INFO::default());
            dup.GetFramePointerShape(size, self.buf.as_mut_ptr() as _, &mut needed, &mut info)?;
            let kind = match info.Type {
                1 => ShapeKind::Monochrome,
                2 => ShapeKind::Color,
                4 => ShapeKind::MaskedColor,
                _ => return Ok(()),
            };
            let img = cursor_image(kind, info.Width, info.Height, info.Pitch, &self.buf);
            if img.width == 0 || img.height == 0 {
                return Ok(());
            }
            let view = |px: &[u8]| -> Result<ID3D11ShaderResourceView> {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: img.width,
                    Height: img.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                };
                let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: img.width * 4, SysMemSlicePitch: 0 };
                let (mut tex, mut srv) = (None, None);
                self.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
                self.device.CreateShaderResourceView(&tex.unwrap(), None, Some(&mut srv))?;
                Ok(srv.unwrap())
            };
            self.shape = Some(Shape { width: img.width, height: img.height, color: view(&img.color)?, invert: img.invert.as_deref().map(view).transpose()? });
            Ok(())
        }
    }

    /// Draws the pointer onto `target`, a copy of `area` (x, y, w, h).
    pub unsafe fn draw(&self, ctx: &ID3D11DeviceContext, target: &ID3D11RenderTargetView, area: (u32, u32, u32, u32)) {
        let (Some((x, y, w, h)), Some(shape)) = (self.rect_in(area), &self.shape) else { return };
        let (aw, ah) = (area.2 as f32, area.3 as f32);
        let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w as i32) as f32, (y + h as i32) as f32);
        let rect = [x0 / aw * 2.0 - 1.0, 1.0 - y0 / ah * 2.0, x1 / aw * 2.0 - 1.0, 1.0 - y1 / ah * 2.0];
        unsafe {
            // Media Foundation shares this device context from its own threads.
            self.lock.Enter();
            ctx.UpdateSubresource(&self.rect, 0, None, rect.as_ptr() as _, 0, 0);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.rect.clone())]));
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: aw, Height: ah, MinDepth: 0.0, MaxDepth: 1.0 }]));
            ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            for (srv, blend) in [(Some(&shape.color), &self.blend), (shape.invert.as_ref(), &self.invert_blend)] {
                if let Some(srv) = srv {
                    ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    ctx.OMSetBlendState(blend, None, 0xffff_ffff);
                    ctx.Draw(4, 0);
                }
            }
            // Unbind, so the encoder can read the texture.
            ctx.OMSetRenderTargets(None, None);
            self.lock.Leave();
        }
    }
}
