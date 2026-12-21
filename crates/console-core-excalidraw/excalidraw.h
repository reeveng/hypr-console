#ifndef CONSOLE_CORE_EXCALIDRAW_H
#define CONSOLE_CORE_EXCALIDRAW_H
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* One editor per thread. Write exactly length UTF-8 bytes before dispatch.
   Null refuses zero bytes or more than 16 MiB. Dispatch invalidates the input.
   Copy the returned number of bytes from reply before the next call.
   Rust owns both buffers. Neither buffer has a trailing zero. */
uint8_t *excalidraw_reserve(uint32_t length);
uint32_t excalidraw_dispatch(void);
const uint8_t *excalidraw_reply(void);

#ifdef __cplusplus
}
#endif
#endif
