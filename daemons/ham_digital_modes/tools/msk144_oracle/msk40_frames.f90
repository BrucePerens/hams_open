! Test harness (ours): print WSJT-X's own MSK40 short-frame encoding of "<CALL1 CALL2> RPT":
! line 1 message sent, line 2 the 12-bit hash of the call pair, line 3 the 40 channel tones.
! Optional argument 2 (>= 10000) bypasses the hash and sends (arg - 10000) as the 16-bit message,
! as WSJT-X's genmsk40 does (the report text must still be one of the 16 valid ones).
program msk40_frames
  use hashing
  character*37 msg, msgsent, hashmsg
  character*12 arg2
  integer itone(144), itype, ichk, ihash, i1, iz
  call getarg(1, msg)
  call getarg(2, arg2)
  ichk = 0
  if (len_trim(arg2) .gt. 0) read(arg2,*) ichk
  call genmsk40(msg, msgsent, ichk, itone, itype)
  if (itype .lt. 0) then
    print '(a)', trim(msgsent)
    stop
  endif
  i1 = index(msg, '>')
  hashmsg = msg(2:i1-1)
  call fmtmsg(hashmsg, iz)
  call hash(hashmsg, 37, ihash)
  print '(a)', trim(msgsent)
  print '(i0)', iand(ihash, 4095)
  print '(40i1)', itone(1:40)
end program
