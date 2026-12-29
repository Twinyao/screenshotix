cbuffer Constants : register(b0)
{
    int2 place;
    int2 extent;
    int2 last;
    int2 along;
    float ratio;
    float light;
    float2 unused;
};

Texture2D<float4> source : register(t0);

static const float3 BRIGHTNESS = float3(0.2126, 0.7152, 0.0722);
static const float BLACK_LEVEL = 16.0 / 255.0;
static const float BRIGHTNESS_RANGE = 219.0 / 255.0;
static const float COLOR_MIDDLE = 128.0 / 255.0;
static const float COLOR_RANGE = 224.0 / 255.0;
static const float BLUE_REACH = 1.8556;
static const float RED_REACH = 1.5748;
static const float SHOULDER = 0.9;

float4 corner(uint index : SV_VertexID) : SV_Position
{
    return float4(index == 1 ? 3 : -1, index == 2 ? -3 : 1, 0, 1);
}

float3 subdued(float3 color)
{
    color = max(color, 0) * light;
    float peak = max(color.r, max(color.g, color.b));
    if (peak > SHOULDER)
    {
        float room = 1 - SHOULDER;
        color *= (1 - room * room / (peak + 1 - 2 * SHOULDER)) / peak;
    }
    return encoded(color);
}

float4 join(float4 position : SV_Position) : SV_Target
{
    float3 color = source.Load(int3(int2(position.xy) - place, 0)).rgb;
    return float4(light > 0 ? subdued(color) : color, 1);
}

float weight(float distance)
{
    float squared = distance * distance;
    if (distance < 1)
    {
        return 1.5 * squared * distance - 2.5 * squared + 1;
    }
    return distance < 2 ? -0.5 * squared * distance + 2.5 * squared - 4 * distance + 2 : 0;
}

float4 shrink(float4 position : SV_Position) : SV_Target
{
    int2 pixel = int2(position.xy);
    int2 across = pixel * (1 - along);
    int limit = dot(extent, along) - 1;
    float center = (dot(pixel, along) + 0.5) * ratio - 0.5;
    float width = max(ratio, 1);
    int final = int(floor(center + 2 * width));
    float3 sum = 0;
    float total = 0;
    [loop] for (int tap = int(ceil(center - 2 * width)); tap <= final; tap++)
    {
        float share = weight(abs(tap - center) / width);
        sum += share * source.Load(int3(across + along * clamp(tap, 0, limit), 0)).rgb;
        total += share;
    }
    return float4(sum / total, 1);
}

float3 shown(int2 pixel)
{
    int2 inside = clamp(pixel, 0, last) - place;
    if (any(inside < 0) || any(inside >= extent))
    {
        return 0;
    }
    return saturate(source.Load(int3(inside, 0)).rgb);
}

float luma(float4 position : SV_Position) : SV_Target
{
    return BLACK_LEVEL + BRIGHTNESS_RANGE * dot(shown(int2(position.xy)), BRIGHTNESS);
}

float2 chroma(float4 position : SV_Position) : SV_Target
{
    int2 pixel = int2(position.xy) * 2;
    float3 color = 0;
    [unroll] for (int row = 0; row < 2; row++)
    {
        color += shown(pixel + int2(-1, row)) + 2 * shown(pixel + int2(0, row)) + shown(pixel + int2(1, row));
    }
    color /= 8;
    float brightness = dot(color, BRIGHTNESS);
    float2 difference = float2(color.b - brightness, color.r - brightness);
    return COLOR_MIDDLE + COLOR_RANGE * difference / float2(BLUE_REACH, RED_REACH);
}
