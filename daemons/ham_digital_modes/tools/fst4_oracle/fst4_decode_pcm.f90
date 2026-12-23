! Test harness (ours): decode one FST4/FST4W period with WSJT-X's own decoder.
!   fst4_decode_pcm <raw-int16-file> <period seconds> <0 FST4 | 1 FST4W> <fa> <fb> <f_rx> <tol>
! Prints one line per decode: text|freq Hz|dt s|snr dB
module fst4_driver_out
  use fst4_decode
  use decoder_engine_types, only: fst4_result
contains
  subroutine cb(this,nutc,sync,nsnr,dt,freq,decoded,nap,qual,ntrperiod,fmid,w50,result)
    class(fst4_decoder), intent(inout) :: this
    integer, intent(in) :: nutc
    real, intent(in) :: sync
    integer, intent(in) :: nsnr
    real, intent(in) :: dt
    real, intent(in) :: freq
    character(len=37), intent(in) :: decoded
    integer, intent(in) :: nap
    real, intent(in) :: qual
    integer, intent(in) :: ntrperiod
    real, intent(in) :: fmid
    real, intent(in) :: w50
    type(fst4_result), optional, intent(in) :: result
    write(*,'(a,"|",f8.2,"|",f6.2,"|",i4)') trim(decoded), freq, dt, nsnr
  end subroutine
end module
program fst4_decode_pcm
  use iso_c_binding
  use fst4_decode
  use fst4_driver_out
  type(fst4_decoder) :: dec
  type(fst4_options) :: opt
  integer(c_int16_t), allocatable :: s(:)
  character(len=256) :: fn, a
  integer :: period, nsamp, status, iwspr
  call getarg(1,fn)
  call getarg(2,a); read(a,*) period
  call getarg(3,a); read(a,*) iwspr
  call getarg(4,a); read(a,*) opt%low_frequency
  call getarg(5,a); read(a,*) opt%high_frequency
  call getarg(6,a); read(a,*) opt%receive_frequency
  call getarg(7,a); read(a,*) opt%tolerance
  opt%period=period
  opt%wspr=(iwspr.eq.1)
  opt%effort=3
  nsamp=period*12000
  allocate(s(nsamp)); s=0
  open(10,file=trim(fn),access='stream',form='unformatted',status='old')
  read(10,end=1) s
1 close(10)
  call dec%initialize()
  call dec%decode_pcm(cb,s,nsamp,opt,status)
end program
