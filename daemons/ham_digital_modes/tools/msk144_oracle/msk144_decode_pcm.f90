! SPDX-License-Identifier: AGPL-3.0-or-later
! Test oracle driver: runs WSJT-X's real-time MSK144 decoder (mskrtd) over a file of raw signed
! 16-bit little-endian 12 kHz mono samples, in half-block steps as WSJT-X does, and prints every
! line it reports. Usage: msk144_decode_pcm FILE [MYCALL HISCALL]  (the calls enable MSK40).
program msk144_decode_pcm
  parameter (NZ=7168, NHALF=NZ/2)
  integer*2 id2(NZ), half(NHALF)
  real*8 pcoeffs(5)
  logical*1 bshmsg, btrain, bswl
  character*256 fname
  character*12 mycall, hiscall
  character*80 line
  character*512 datadir

  call get_command_argument(1,fname)
  call get_command_argument(2,mycall)
  call get_command_argument(3,hiscall)
  bshmsg=hiscall.ne.' '
  btrain=.false.
  bswl=.false.
  pcoeffs=0.d0
  datadir='.'
  id2=0
  open(10,file=fname,access='stream',status='old')
  nblock=0
  do
     read(10,iostat=ios) half
     if(ios.ne.0) exit
     id2(1:NHALF)=id2(NHALF+1:NZ)
     id2(NHALF+1:NZ)=half
     nblock=nblock+1
     tsec=(nblock-1)*NHALF/12000.0
     call mskrtd(id2,0,tsec,100,1500,3,mycall,hiscall,bshmsg,btrain,pcoeffs,  &
          bswl,datadir,line)
     n=index(line,char(0))
     if(n.gt.1) write(*,'(a)') line(1:n-1)
  enddo
end program msk144_decode_pcm
