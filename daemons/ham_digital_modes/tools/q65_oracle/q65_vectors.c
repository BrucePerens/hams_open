// SPDX-License-Identifier: AGPL-3.0-or-later
// Test oracle driver: reads lines of 13 six-bit symbols from stdin, prints the 63-symbol Q65 codeword (after the two CRC symbols are punctured).
#include <stdio.h>
#include <stdlib.h>
#include "q65.h"
#include "qra15_65_64_irr_e23.h"
int main(void) {
    q65_codec_ds codec;
    if (q65_init(&codec, &qra15_65_64_irr_e23) < 0) return 2;
    int in[15], out[65];
    for (;;) {
        for (int i = 0; i < 13; i++) if (scanf("%d", &in[i]) != 1) return 0;
        if (q65_encode(&codec, out, in) < 0) return 3;
        for (int i = 0; i < 63; i++) printf("%d%c", out[i], i == 62 ? '\n' : ' ');
    }
}
