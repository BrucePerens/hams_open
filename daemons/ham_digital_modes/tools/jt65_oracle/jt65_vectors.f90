program jt65_vectors
  use iso_c_binding
  interface
    subroutine gen65(m,ichk,s,it,ity) bind(c,name='gen65')
      import
      character(kind=c_char) :: m(23), s(23)
      integer :: ichk, it(126), ity
    end subroutine
  end interface
  character(kind=c_char) :: m0(23), s0(23)
  character*22 msg, sent
  integer itone(126), itype, i
  character*80 line
  do
    read(*,'(a)',end=9) line
    msg = line(1:22)
    do i=1,22
      m0(i)=msg(i:i)
    enddo
    m0(23)=char(0)
    call gen65(m0,0,s0,itone,itype)
    do i=1,22
      sent(i:i)=s0(i)
    enddo
    write(*,'(a22,"|",i1,"|",126i3)') sent, itype, itone
  enddo
9 continue
end program
