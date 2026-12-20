/* Minimal bare-metal Cortex-M3 firmware fixture for embedded cross-compilation qualification */
#include <stdint.h>

extern uint32_t _estack;
extern uint32_t _sdata;
extern uint32_t _edata;

volatile uint32_t g_checksum = 0u;

void Reset_Handler(void);

__attribute__((section(".isr_vector")))
const uint32_t vector_table[2] = {
    (uint32_t)&_estack,
    (uint32_t)Reset_Handler,
};

uint32_t crc_accumulate(uint32_t init, uint32_t count) {
    uint32_t acc = init ^ 0xA5A55A5Au;
    for (uint32_t i = 0; i < count; ++i) {
        acc = (acc << 5) + acc + i;
    }
    return acc;
}

void Reset_Handler(void) {
    g_checksum = crc_accumulate(0x12345678u, 16u);
    while (1) {
    }
}
