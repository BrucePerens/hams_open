program jt9_vectors
  character*22 msg, sent
  character*80 line
  integer itone(85), itype
  do
    read(*,'(a)',end=9) line
    msg = line(1:22)
    call gen9(msg,0,sent,itone,itype)
    write(*,'(a22,"|",i1,"|",85i2)') sent, itype, itone
  enddo
9 continue
end program
