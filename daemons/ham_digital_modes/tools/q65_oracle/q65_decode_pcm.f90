! Test harness (ours): decode one Q65 period with WSJT-X's own decoder.
!   q65_decode_pcm <raw-int16-file> <period seconds> <sub-mode 0-4 for A-E> <fa> <fb> <f_rx> <tol>
! Prints one line per decode: text|freq Hz|dt s|snr dB|copied (the spare 78th bit, Pileup's #)
module q65_driver_out
  use q65_decode
contains
  subroutine cb(this,nutc,snr1,nsnr,dt,freq,decoded,idec,nused,ntrperiod,iflagdec)
    class(q65_decoder), intent(inout) :: this
    integer, intent(in) :: nutc
    real, intent(in) :: snr1
    integer, intent(in) :: nsnr
    real, intent(in) :: dt
    real, intent(in) :: freq
    character(len=37), intent(in) :: decoded
    integer, intent(in) :: idec
    integer, intent(in) :: nused
    integer, intent(in) :: ntrperiod
    integer, intent(in) :: iflagdec
    write(*,'(a,"|",f8.2,"|",f6.2,"|",i4,"|",i1)') trim(decoded), freq, dt, nsnr, iflagdec
  end subroutine
end module
program q65_decode_pcm
  use iso_c_binding
  use q65_decode
  use q65_driver_out
  type(q65_decoder) :: dec
  type(q65_options) :: opt
  integer(c_int16_t), allocatable :: s(:)
  character(len=256) :: fn, a
  integer :: nsamp, status
  call getarg(1,fn)
  call getarg(2,a); read(a,*) opt%period
  call getarg(3,a); read(a,*) opt%submode
  call getarg(4,a); read(a,*) opt%low_frequency
  call getarg(5,a); read(a,*) opt%high_frequency
  call getarg(6,a); read(a,*) opt%receive_frequency
  call getarg(7,a); read(a,*) opt%tolerance
  opt%effort=3
  nsamp=opt%period*12000
  allocate(s(nsamp)); s=0
  open(10,file=trim(fn),access='stream',form='unformatted',status='old')
  read(10,end=1) s
1 close(10)
  call dec%initialize()
  call dec%decode_pcm(cb,s,nsamp,opt,0_c_int64_t,status)
end program
