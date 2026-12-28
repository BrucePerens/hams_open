! Stand-in for WSJT-X's FFT routine (ours): q65sim only calls it to apply Doppler spread, which the oracle runs without (fDop 0).
subroutine four2a(a, nfft, ndim, isign, iform)
  complex a(*)
  stop 'q65sim: Doppler spread needs an FFT; run with fDop 0'
end subroutine
