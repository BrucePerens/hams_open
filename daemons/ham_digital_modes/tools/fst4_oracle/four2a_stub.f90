! Stand-in for WSJT-X's FFT routine (ours): the oracle's simulator is only used without fading, which never calls it.
subroutine four2a(a, nfft, ndim, isign, iform)
  complex a(*)
  stop 'fst4sim: fading needs an FFT; run without Watterson or Lorentzian fading'
end subroutine
