// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only stand-in for MMDVM's hardware layer. See ../README.md.
#pragma once
// The CMSIS-DSP types and the two q15 FIR functions used, written from their documented behaviour
// (coefficients in time-reversed order, result shifted right 15 and saturated).
#include <stdint.h>
#include <string.h>
typedef int16_t q15_t;
typedef int32_t q31_t;
typedef int64_t q63_t;

static inline q15_t sat15(q63_t v) { return v > 32767 ? 32767 : v < -32768 ? -32768 : q15_t(v); }

struct arm_fir_instance_q15 {
  uint16_t numTaps;
  q15_t* pState;  // the last numTaps - 1 inputs
  const q15_t* pCoeffs;
};

static inline void arm_fir_fast_q15(arm_fir_instance_q15* f, const q15_t* in, q15_t* out, uint32_t n) {
  for (uint32_t i = 0; i < n; i++) {
    memmove(f->pState, f->pState + 1, (f->numTaps - 1) * sizeof(q15_t));
    f->pState[f->numTaps - 1] = in[i];
    q63_t acc = 0;
    for (uint16_t k = 0; k < f->numTaps; k++)
      acc += q31_t(f->pState[k]) * f->pCoeffs[k];
    out[i] = sat15(acc >> 15);
  }
}

struct arm_fir_interpolate_instance_q15 {
  uint8_t L;
  uint16_t phaseLength;
  const q15_t* pCoeffs;
  q15_t* pState;  // the last phaseLength - 1 inputs
};

static inline void arm_fir_interpolate_q15(const arm_fir_interpolate_instance_q15* f, const q15_t* in, q15_t* out, uint32_t n) {
  for (uint32_t i = 0; i < n; i++) {
    memmove(f->pState, f->pState + 1, (f->phaseLength - 1) * sizeof(q15_t));
    f->pState[f->phaseLength - 1] = in[i];
    for (uint32_t p = 0; p < f->L; p++) {
      q63_t acc = 0;
      for (uint32_t k = 0; k < f->phaseLength; k++)
        acc += q31_t(f->pState[k]) * f->pCoeffs[(f->L - 1 - p) + k * f->L];
      *out++ = sat15(acc >> 15);
    }
  }
}
