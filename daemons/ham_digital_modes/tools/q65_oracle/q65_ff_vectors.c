// SPDX-License-Identifier: AGPL-3.0-or-later
// Test oracle driver: WSJT-X's fast-fading Q65 metric (q65_intrinsics_fastfading) on made-up energies.
// Usage: q65_ff_vectors <submode 0-4> <B90Ts> <model 0 Gaussian | 1 Lorentzian>
// Energies: a 31-bit linear congruential generator, e = 0.1 + ((state >> 8) & 0xfff) / 400, plus 20 on the bin at the centre of
// tone (7 n) mod 64 of symbol n. Prints the metric's Es/No, then the probabilities of tones 0 to 63 of symbols 0, 1, 2 and 62.
#include <stdio.h>
#include <stdlib.h>
#include "q65.h"
#include "qra15_65_64_irr_e23.h"
int main(int argc, char **argv) {
    if (argc != 4) return 1;
    int sub = atoi(argv[1]), model = atoi(argv[3]);
    float b90ts = (float)atof(argv[2]);
    q65_codec_ds codec;
    if (q65_init(&codec, &qra15_65_64_irr_e23) < 0) return 2;
    int nM = 64, nN = 63, tone_bins = 1 << sub, per_sym = nM * (2 + tone_bins);
    float *e = malloc(sizeof(float) * per_sym * nN), *p = malloc(sizeof(float) * nM * nN);
    unsigned state = 12345;
    for (int i = 0; i < per_sym * nN; i++) {
        state = (state * 1103515245u + 12345u) & 0x7fffffffu;
        e[i] = 0.1f + (float)((state >> 8) & 0xfff) / 400.0f;
    }
    for (int n = 0; n < nN; n++) e[n * per_sym + nM + ((7 * n) % 64) * tone_bins] += 20.0f;
    if (q65_intrinsics_fastfading(&codec, p, e, sub, b90ts, model) < 0) return 3;
    printf("%.6f\n", codec.ffEsNoMetric);
    int rows[4] = {0, 1, 2, 62};
    for (int r = 0; r < 4; r++) {
        for (int t = 0; t < 64; t++) printf("%.6e%c", p[rows[r] * 64 + t], t == 63 ? '\n' : ' ');
    }
    return 0;
}
