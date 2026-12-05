// Ported unchanged from Crunda's client/resources/shaders/bloom_lightblur.fs; keep it that way so changes port across.
// Road Toads runs it as two passes between separate targets (src/lighting.rs).

#version 330

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;
uniform vec2 blurDirection; // (1,0) for horizontal pass, (0,1) for vertical pass
uniform float blurRadius; // Blur radius scale factor
uniform int kernelSize; // Number of samples on each side of center (max 8)

out vec4 finalColor;

void main()
{
    vec2 texelSize = 1.0 / textureSize(texture0, 0);
    
    // Gaussian weights for up to 17-tap kernel (8 samples each side + center)
    float weights[9] = float[](
        0.227027,   // Center
        0.1945946,  // 1
        0.1216216,  // 2
        0.054054,   // 3
        0.016216,   // 4
        0.0037,     // 5
        0.0006,     // 6
        0.0001,     // 7
        0.00001     // 8
    );
    
    // Clamp kernel size to valid range
    int actualKernelSize = min(kernelSize, 8);
    
    // Sample center pixel
    vec4 result = texture(texture0, fragTexCoord) * weights[0];
    
    // Sample surrounding pixels
    for (int i = 1; i <= actualKernelSize; i++) {
        vec2 offset = blurDirection * texelSize * float(i) * blurRadius;
        
        // Sample in both directions
        result += texture(texture0, fragTexCoord + offset) * weights[i];
        result += texture(texture0, fragTexCoord - offset) * weights[i];
    }
    
    finalColor = result;
}