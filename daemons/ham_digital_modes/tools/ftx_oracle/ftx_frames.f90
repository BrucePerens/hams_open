! Test harness (ours): print WSJT-X's own FT8 and FT4 packing/encoding for one message:
! line 1 message sent, line 2 the 77 message bits, line 3 FT8 tones (79), line 4 FT4 tones (103).
program ftx_frames
  use packjt77
  character*37 msg, msgsent
  integer*1 msgbits(77), bits4(77)
  integer itone(79), i4tone(103), i3, n3
  call getarg(1, msg)
  call genft8(msg, i3, n3, msgsent, msgbits, itone)
  print '(a)', trim(msgsent)
  print '(77i1)', msgbits
  print '(79i1)', itone
  bits4 = 0
  call genft4(msg, 0, msgsent, bits4, i4tone)
  print '(103i1)', i4tone
end program
