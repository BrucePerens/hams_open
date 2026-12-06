! Test harness (ours): print the 34-bit frames WSJT-X's own packer produces for a message,
! one per line, then the channel tones of the whole transmission on one line.
! Usage: jtty_frames "MESSAGE"
program jtty_frames
  use jtty_mod
  character(len=80) :: umsg
  character(len=34) :: c32(MAX_FRAMES)
  integer :: nframes, itone(59*MAX_FRAMES), nsym, i
  call getarg(1, umsg)
  call pack_jtty(umsg, c32, nframes)
  if (nframes .le. 0) then
     print '(a)', 'NONE'
     stop
  endif
  do i = 1, nframes
     print '(a)', c32(i)
  enddo
  call genjtty(umsg, itone, nsym)
  print '(*(i1))', itone(1:nsym)
end program
