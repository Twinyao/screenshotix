cbuffer Constants : register(b0)
{
    int2 start;
    int2 right;
    int2 down;
    int2 pointer_place;
    int2 pointer_size;
    int is_pointer_inverting;
    float white;
    int4 unused;
};

Texture2D<float4> desk_picture : register(t0);
Texture2D<float4> pointer_picture : register(t1);

float3 decoded(float3 color)
{
    return color <= 0.04045 ? color / 12.92 : pow(max((color + 0.055) / 1.055, 0), 2.4);
}

float4 desk(float4 position : SV_Position) : SV_Target
{
    int2 pixel = int2(position.xy);
    float3 color = desk_picture.Load(int3(start + right * pixel.x + down * pixel.y, 0)).rgb;
    int2 inside = pixel - pointer_place;
    if (any(inside < 0) || any(inside >= pointer_size))
    {
        return float4(color, 1);
    }
    float4 ink = pointer_picture.Load(int3(inside, 0));
    if (is_pointer_inverting == 0)
    {
        float3 paint = white > 0 ? decoded(ink.rgb / max(ink.a, 0.001)) * white * ink.a : ink.rgb;
        return float4(color * (1 - ink.a) + paint, 1);
    }
    if (ink.a > 0.5 && !any(ink.rgb))
    {
        return float4(color, 1);
    }
    float3 below = white > 0 ? encoded(saturate(color / white)) : color;
    uint3 kept = ink.a > 0.5 ? uint3(round(saturate(below) * 255)) : 0;
    float3 mixed = float3(kept ^ uint3(round(ink.rgb * 255))) / 255;
    return float4(white > 0 ? decoded(mixed) * white : mixed, 1);
}
