! Test oracle driver (ours): WSJT-X's own Q65 a priori masks.
!   q65_ap_vectors <mycall> <hiscall> <pileup 0|1>
! Prints, for AP types 1 to 6, "type mask symbols" (78 characters each: the 77 message bits and the spare bit).
program q65_ap_vectors
  use packjt77, only: pack77_state, initialize_pack77_state
  type(pack77_state), target :: knowledge
  character(len=12) :: mycall, hiscall
  character(len=16) :: a
  integer :: apsym0(58), aph10(10), apmask(78), apsymbols(78), iaptype, k, pile
  integer :: nq(6), ip(6)
  logical :: lpile
  data nq/0,0,1,3,3,3/
  data ip/1,2,2,2,3,4/
  call getarg(1,mycall)
  call getarg(2,hiscall)
  call getarg(3,a); read(a,*) pile
  lpile = pile.eq.1
  call initialize_pack77_state(knowledge)
  call ft8apset(mycall,hiscall,0,apsym0,aph10,knowledge)
  where(apsym0.eq.-1) apsym0=0
  do k=1,6
    apmask=0; apsymbols=0
    call q65_ap(nq(k),ip(k),0,lpile,.false.,iaptype,apsym0,apmask,apsymbols)
    write(*,'(i1,1x,78i1,1x,78i1)') iaptype, apmask, apsymbols
  end do
end program
