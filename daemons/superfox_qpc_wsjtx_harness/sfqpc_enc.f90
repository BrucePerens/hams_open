! SPDX-License-Identifier: GPL-3.0-or-later
! Our driver around WSJT-X's compiled encoder, used as a black box: arbitrary information symbols in, code symbols out.
! The call shape (y(0:127) out, xin(0:49) in, integer*1) is taken from the one call line in lib/superfox/sftx_sub.f90.
! stdin: one line per codeword, 50 integers 0..127.  stdout: one line per codeword, 128 integers.
program sfqpc_enc
  use qpc_mod
  implicit none
  integer*1 xin(0:49), y(0:127)
  integer v(0:49), i, ios
  do
    read(*,*,iostat=ios) v
    if (ios /= 0) exit
    xin = int(v, 1)
    y = 0
    call qpc_encode(y, xin)
    print '(128i4)', (iand(int(y(i)), 255), i = 0, 127)
  end do
end program
