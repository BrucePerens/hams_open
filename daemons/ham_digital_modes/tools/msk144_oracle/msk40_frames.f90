! Test harness (ours): print WSJT-X's own MSK40 (short message) encoding for one "<CALL1 CALL2> report" message:
! line 1 message sent, line 2 the 16 message bits (bit 1 first), line 3 the 32-bit codeword, line 4 the 40 channel
! tones, line 5 the 12-bit call-pair hash.
program msk40_frames
  use hashing
  character*37 msg, msgsent, hashmsg
  integer*1 message(16), cw(32)
  integer i4tone(144), i4t2(144), itype, ig, i, i1, ihash, irpt
  character*37 ms2
  call getarg(1, msg)
  call genmsk40(msg, msgsent, 0, i4tone, itype)
  print '(a)', trim(msgsent)
  i1 = index(msg, '>')
  hashmsg = msg(2:i1-1)
  call fmtmsg(hashmsg, iz)
  call hash(hashmsg, 37, ihash)
  ihash = iand(ihash, 4095)
  ! the report index is the one whose forced-message encoding reproduces the tones
  irpt = -1
  do i = 0, 15
    call genmsk40(msg, ms2, 10000+16*ihash+i, i4t2, itype)
    if (all(i4t2(1:40) .eq. i4tone(1:40))) irpt = i
  enddo
  ig = 16*ihash + irpt
  do i = 1, 16
    message(i) = iand(1, ishft(ig, 1-i))
  enddo
  print '(16i1)', message
  call encode_msk40(message, cw)
  print '(32i1)', cw
  print '(40i1)', i4tone(1:40)
  print '(i0)', ihash
end program
