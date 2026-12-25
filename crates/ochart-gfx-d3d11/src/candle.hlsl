// OChart M0 spike A HLSL: instanced candlesticks, grid lines and textured axis labels.
// Compiled at runtime through d3dcompiler_47.dll (see shader.rs).

cbuffer CandleConstants : register(b0)
{
    float4 viewport;   // width, height, unused, unused
    float4 plot;       // left, top, width, height in pixels
    float4 x_range;    // x_min, x_max, candle_count, unused
    float4 y_range;    // y_min, y_max, unused, unused
    float4 up_color;
    float4 down_color;
};

struct CandleVSOut
{
    float4 position : SV_Position;
    float4 color : COLOR0;
};

// One instance per candle; 12 vertices expand into a body quad and a wick quad.
CandleVSOut CandleVS(float index : TEXCOORD0,
                     float open : TEXCOORD1,
                     float high : TEXCOORD2,
                     float low : TEXCOORD3,
                     float close : TEXCOORD4,
                     uint vertex_id : SV_VertexID)
{
    CandleVSOut output;

    uint quad = vertex_id / 6;
    uint corner = vertex_id % 6;
    float u = (corner == 1 || corner == 3 || corner == 4) ? 1.0 : 0.0;
    float v = (corner == 2 || corner == 4 || corner == 5) ? 1.0 : 0.0;

    float span = max(x_range.y - x_range.x, 1.0e-4);
    float slot = plot.z / span;
    float center_x = plot.x + (index + 0.5 - x_range.x) * slot;

    float body_top_price = max(open, close);
    float body_bottom_price = min(open, close);
    float top_price = (quad == 0) ? body_top_price : high;
    float bottom_price = (quad == 0) ? body_bottom_price : low;

    float price_span = max(y_range.y - y_range.x, 1.0e-6);
    float top_y = plot.y + (y_range.y - top_price) / price_span * plot.w;
    float bottom_y = plot.y + (y_range.y - bottom_price) / price_span * plot.w;

    if (quad == 0)
    {
        float minimum_height = 1.0;
        if (bottom_y - top_y < minimum_height)
        {
            float middle = 0.5 * (top_y + bottom_y);
            top_y = middle - 0.5 * minimum_height;
            bottom_y = middle + 0.5 * minimum_height;
        }
    }

    float half_width = (quad == 0) ? clamp(slot * 0.34, 0.5, 6.0) : 0.5;
    float px = center_x + (u * 2.0 - 1.0) * half_width;
    float py = top_y + (bottom_y - top_y) * v;

    output.position = float4(px / viewport.x * 2.0 - 1.0,
                             1.0 - py / viewport.y * 2.0,
                             0.0, 1.0);
    output.color = (close >= open) ? up_color : down_color;
    return output;
}

float4 CandlePS(CandleVSOut input) : SV_Target
{
    return input.color;
}

struct GridVSIn
{
    float2 position : POSITION;
    float4 color : COLOR0;
};

struct GridVSOut
{
    float4 position : SV_Position;
    float4 color : COLOR0;
};

GridVSOut GridVS(GridVSIn input)
{
    GridVSOut output;
    output.position = float4(input.position, 0.0, 1.0);
    output.color = input.color;
    return output;
}

float4 GridPS(GridVSOut input) : SV_Target
{
    return input.color;
}

struct TextVSIn
{
    float2 position : POSITION;
    float2 uv : TEXCOORD0;
};

struct TextVSOut
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

TextVSOut TextVS(TextVSIn input)
{
    TextVSOut output;
    output.position = float4(input.position, 0.0, 1.0);
    output.uv = input.uv;
    return output;
}

Texture2D axis_texture : register(t0);
SamplerState axis_sampler : register(s0);

float4 TextPS(TextVSOut input) : SV_Target
{
    float4 sample_color = axis_texture.Sample(axis_sampler, input.uv);
    return float4(sample_color.rgb, 1.0);
}
