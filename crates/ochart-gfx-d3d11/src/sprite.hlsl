// OChart generic 2D pipeline: pixel-space triangle batches with solid or alpha-mask textured
// vertices. Compiled at runtime through d3dcompiler_47.dll (see shader.rs).

cbuffer ViewportConstants : register(b0)
{
    float4 viewport; // width, height, unused, unused
};

Texture2D<float> alpha_texture : register(t0);
SamplerState alpha_sampler : register(s0);

struct SpriteVSIn
{
    float2 position : POSITION;
    float2 uv : TEXCOORD0;
    float4 color : COLOR0;
};

struct SpriteVSOut
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float4 color : COLOR0;
};

SpriteVSOut SpriteVS(SpriteVSIn input)
{
    SpriteVSOut output;
    float x = input.position.x / viewport.x * 2.0 - 1.0;
    float y = 1.0 - input.position.y / viewport.y * 2.0;
    output.position = float4(x, y, 0.0, 1.0);
    output.uv = input.uv;
    output.color = input.color;
    return output;
}

float4 SpritePS(SpriteVSOut input) : SV_Target
{
    float coverage = alpha_texture.Sample(alpha_sampler, input.uv);
    return float4(input.color.rgb, input.color.a * coverage);
}
