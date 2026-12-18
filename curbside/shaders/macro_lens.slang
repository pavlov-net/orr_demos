#include "orr_root.h"
import orr_shaders;

struct Root
{
    TextureIndex source;
    TextureIndex depth;
    WImage2D<float4> target;
    SamplerIndex linear_clamp;
    uint width;
    uint height;
    float focus_over_near;
    float far_radius;
    float max_radius;
    uint pad0;
    uint64_t pad1;
}
ORR_ROOT(Root);

float coc(float z)
{
    return clamp(root.far_radius * (1.0 - root.focus_over_near * z),
                 -root.max_radius, root.max_radius);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint2 extent = uint2(root.width, root.height);
    if (any(id.xy >= extent))
        return;
    Texture2D<float4> scene = root.source.get<Texture2D<float4>>();
    Texture2D<float> depth = root.depth.get<Texture2D<float>>();
    float4 center = scene.Load(int3(id.xy, 0));
    float radius = abs(coc(depth.Load(int3(id.xy, 0))));
    if (radius < 0.65)
    {
        root.target.store(id.xy, center);
        return;
    }

    // An equal-area spiral over the pupil. A foreground edge in focus
    // cannot bleed into a distant point's blur disc.
    float rot = TWO_PI * frac(52.982 * frac(dot(float2(id.xy), float2(0.06711, 0.00584))));
    float2 axis = float2(cos(rot), sin(rot));
    float3 sum = center.rgb;
    float weight = 1.0;
    uint taps = radius > 4.0 ? 64 : 16;
    for (uint i = 1; i <= taps; ++i)
    {
        float distance = radius * sqrt(float(i) / float(taps));
        float2 pos = float2(id.xy) + 0.5 + axis * distance;
        int2 p = int2(clamp(pos, 0.0, float2(extent - 1)));
        float other = abs(coc(depth.Load(int3(p, 0))));
        float contribution = saturate(other - distance + 0.5);
        float3 incoming = scene.SampleLevel(root.linear_clamp.get(), pos / float2(extent), 0).rgb;
        sum += incoming * contribution;
        weight += contribution;
        axis = float2(-0.7373689 * axis.x - 0.6754903 * axis.y,
                       0.6754903 * axis.x - 0.7373689 * axis.y);
    }
    float3 color = lerp(center.rgb, sum / weight, smoothstep(0.65, 1.5, radius));
    root.target.store(id.xy, float4(color, center.a));
}
