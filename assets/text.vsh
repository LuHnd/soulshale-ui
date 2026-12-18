#version 330
#extension GL_ARB_separate_shader_objects : require

#ifdef AFFECTED_BY_FOG_AND_LIGHT
#include <minecraft:fog.glsl>
#include <minecraft:sample_lightmap.glsl>
#endif

#include <minecraft:dynamictransforms.glsl>
#include <minecraft:projection.glsl>

layout(location = 0) in vec3 Position;
layout(location = 1) in vec4 Color;
layout(location = 2) in vec2 UV0;
#ifdef AFFECTED_BY_FOG_AND_LIGHT
layout(location = 3) in ivec2 UV2;
#endif

#ifdef AFFECTED_BY_FOG_AND_LIGHT
uniform sampler2D Sampler2;
layout(location = 0) out float sphericalVertexDistance;
layout(location = 1) out float cylindricalVertexDistance;
#endif

layout(location = 2) out vec4 vertexColor;
layout(location = 3) out vec2 texCoord0;

// soulshale-hud. Boss bar names whose color channels all end in binary 011 are HUD lines: they
// move from their boss bar row (top center) to the top-left corner, one under another. Their
// text adds up to zero width, so it starts at the screen's center whatever it says.
const float BAR_TOP = 3.0;
const float BAR_STEP = 19.0;
const float LINE = 10.0;
const vec2 CORNER = vec2(4.0, 4.0);

bool hud(vec4 color) {
    ivec3 c = ivec3(round(color.rgb * 255.0));
    return (c.r & 7) == 3 && (c.g & 7) == 3 && (c.b & 7) == 3;
}

void main() {
    vec4 pos = ProjMat * ModelViewMat * vec4(Position, 1.0);
    // The GUI is drawn with an orthographic projection in GUI pixels.
    if (ProjMat[3][3] == 1.0 && hud(Color)) {
        vec2 scale = vec2(ProjMat[0][0], ProjMat[1][1]);
        vec2 origin = vec2(ProjMat[3][0], ProjMat[3][1]);
        vec2 gui = (pos.xy - origin) / scale;
        float width = 2.0 / abs(scale.x);
        float row = floor((gui.y - BAR_TOP + 2.0) / BAR_STEP);
        gui.x += CORNER.x - floor(width / 2.0);
        gui.y += CORNER.y + row * LINE - (BAR_TOP + row * BAR_STEP);
        pos.xy = gui * scale + origin;
    }
    gl_Position = pos;

#ifdef AFFECTED_BY_FOG_AND_LIGHT
    sphericalVertexDistance = fog_spherical_distance(Position);
    cylindricalVertexDistance = fog_cylindrical_distance(Position);
    vertexColor = Color * sample_lightmap(Sampler2, UV2);
#else
    vertexColor = Color;
#endif
    texCoord0 = UV0;
}
