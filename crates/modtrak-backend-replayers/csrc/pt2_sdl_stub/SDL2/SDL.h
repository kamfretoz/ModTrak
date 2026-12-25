#pragma once

#include <stddef.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <math.h>

typedef int32_t SDL_Scancode;
typedef int32_t SDL_Keycode;
typedef struct SDL_Rect {
    int x;
    int y;
    int w;
    int h;
} SDL_Rect;
typedef void SDL_Window;
typedef void SDL_Renderer;
typedef void SDL_Texture;
typedef void SDL_Thread;
typedef void SDL_Cursor;
