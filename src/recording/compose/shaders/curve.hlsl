float3 encoded(float3 color)
{
    return color <= 0.0031308 ? 12.92 * color : 1.055 * pow(max(color, 0.0031308), 1 / 2.4) - 0.055;
}
