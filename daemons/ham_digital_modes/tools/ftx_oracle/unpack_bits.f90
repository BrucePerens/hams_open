! Test harness (ours): read 77-bit strings (one per line) on stdin, print WSJT-X's own unpacking of each
! with an empty hash table: "1|message" if it unpacks, "0|message" if not.
program unpack_bits
  use packjt77
  character*77 c77
  character*37 msg
  logical ok
  type(pack77_state), target :: st
  integer ios
  do
    read(*,'(a)',iostat=ios) c77
    if(ios.ne.0) exit
    call reset_pack77_state(st)
    call swap_legacy_pack77_state(st)
    call unpack77(c77,0,msg,ok)
    call swap_legacy_pack77_state(st)
    if(ok) then
      print '(a)', '1|'//trim(msg)
    else
      print '(a)', '0|'//trim(msg)
    endif
  enddo
end program
