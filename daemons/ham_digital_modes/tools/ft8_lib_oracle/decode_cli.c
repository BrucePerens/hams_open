// SPDX-License-Identifier: AGPL-3.0-or-later
// Test oracle only: decode one 12 kHz mono 16-bit WAV slot with ft8_lib and print
// "text|snr|freq_hz|time_s" lines. Built by build.sh; never linked into product code.
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <math.h>

typedef struct Ft8Session Ft8Session;
Ft8Session* ft8_session_new(int sample_rate, float f_min, float f_max);
void ft8_session_process(Ft8Session* s, const float* frame);
int ft8_session_block_size(const Ft8Session* s);
int ft8_session_decode(Ft8Session* s, char (*out_messages)[35], int* out_snr, float* out_freq_hz,
                       float* out_time_s, int max_messages);

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    FILE* f = fopen(argv[1], "rb");
    if (!f) return 2;
    fseek(f, 0, SEEK_END);
    long n = (ftell(f) - 44) / 2;
    fseek(f, 44, SEEK_SET);
    int16_t* pcm = malloc(n * 2);
    if (fread(pcm, 2, n, f) != (size_t)n) return 2;
    fclose(f);
    Ft8Session* s = ft8_session_new(12000, 200.0f, 3000.0f);
    int bs = ft8_session_block_size(s);
    float* blk = malloc(bs * sizeof(float));
    for (long o = 0; o + bs <= n; o += bs) {
        for (int i = 0; i < bs; i++) blk[i] = pcm[o + i] / 32768.0f;
        ft8_session_process(s, blk);
    }
    char msgs[50][35];
    int snr[50];
    float fr[50], tm[50];
    int c = ft8_session_decode(s, msgs, snr, fr, tm, 50);
    for (int i = 0; i < c; i++) printf("%s|%d|%.1f|%.2f\n", msgs[i], snr[i], fr[i], tm[i]);
    return 0;
}
