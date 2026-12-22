! Test harness (ours): print WSJT-X's own MSK144 encoding for one message:
! line 1 message sent, line 2 the 77 message bits, line 3 the 128-bit codeword, line 4 the 144 channel tones.
program msk144_frames
  use packjt77
  character*37 msg, msgsent
  character*77 c77
  integer*1 msgbits(77), cw(128)
  integer i4tone(144), itype, i3, n3, ps
  call getarg(1, msg)
  call genmsk_128_90(msg, 0, msgsent, i4tone, itype)
  print '(a)', trim(msgsent)
  call pack77(msgsent, i3, n3, c77, status=ps)
  read(c77,"(77i1)") msgbits
  call encode_128_90(msgbits, cw)
  print '(77i1)', msgbits
  print '(128i1)', cw
  print '(144i1)', i4tone
end program
