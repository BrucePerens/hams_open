! Test harness (ours): print WSJT-X's own FST4/FST4W encoding for one message per input line.
! stdin line: "W|message" (W = 0: FST4, 1: FST4W / prefer the 50-bit packing).
! Output per line: message sent | iwspr out | message bits (101 or 74) | 240-bit codeword | 160 tones
program fst4_vectors
  character*37 msg, sent
  character*80 line
  integer*1 msgbits(101), cw(240)
  integer i4tone(160), iwspr, i
  do
    read(*,'(a)',end=9) line
    msg = line(3:)
    read(line(1:1),'(i1)') iwspr
    call genfst4(msg, 0, sent, msgbits, i4tone, iwspr)
    cw = 0
    if (iwspr .eq. 0) then
      call encode240_101(msgbits, cw)
      write(*,'(a37,"|",i1,"|",101i1,"|",240i1,"|",160i1)') sent, iwspr, msgbits, cw, i4tone
    else
      call encode240_74(msgbits(1:74), cw)
      write(*,'(a37,"|",i1,"|",74i1,"|",240i1,"|",160i1)') sent, iwspr, msgbits(1:74), cw, i4tone
    endif
  enddo
9 continue
end program
