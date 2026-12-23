! Test harness (ours): WSJT-X's own FT8 Fox waveform (foxgen_for_state: slots, 48 kHz sum, normalisation, foxfilt band-pass).
! Usage: fox_wave <nfreq> <out.f32> "msg1" ["msg2" ... up to 5]   writes the 79*7680 samples as raw little-endian float32.
program fox_wave
  use fox_tx, only: foxgen_for_state
  use ft8_codec_context, only: get_ft8_codec_state
  use packjt77, only: pack77_state
  implicit none
  integer, parameter :: NN = 79, NSPS = 7680
  type(pack77_state), pointer :: state
  character*40 cmsg(5)
  character*1000 arg
  character*37 msgsent(5)
  integer itone(NN, 5), nslots, nfreq, i
  integer*1 msgbits(77, 5)
  real, allocatable :: wave(:)
  nslots = command_argument_count() - 2
  call get_command_argument(1, arg); read(arg, *) nfreq
  call get_command_argument(2, arg)
  do i = 1, nslots
    call get_command_argument(i + 2, cmsg(i))
  end do
  allocate(wave(NN * NSPS))
  state => get_ft8_codec_state()
  call foxgen_for_state(state, nslots, cmsg, nfreq, wave, msgsent, itone, msgbits)
  open(10, file=trim(arg), access='stream', form='unformatted', status='replace')
  write(10) wave
  close(10)
end program
