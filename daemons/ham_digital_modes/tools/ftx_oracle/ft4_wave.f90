! Test harness (ours): print the WSJT-X FT4 transmit waveform (12 kHz samples, one per line) for a message.
! Usage: ft4_wave "MESSAGE" f0
program ft4_wave
  character*37 msg, msgsent
  character*16 arg
  integer*1 msgbits(77)
  integer i4tone(103)
  real f0
  real wave(105*576)
  complex cwave(1)
  call getarg(1, msg)
  call getarg(2, arg)
  read(arg,*) f0
  call genft4(msg, 0, msgsent, msgbits, i4tone)
  call gen_ft4wave(i4tone, 103, 576, 12000.0, f0, cwave, wave, 0, 105*576)
  do i = 1, 105*576
     write(*,'(f10.6)') wave(i)
  enddo
end program
