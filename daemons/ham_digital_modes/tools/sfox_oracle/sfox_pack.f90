! Test harness (ours): WSJT-X's own SuperFox message packer (sfox_pack_for_state).
! Usage: sfox_pack "<pieces line>" <ckey 10 chars: 4 filler + 6-digit number> <moreCQs 0|1> <free text or empty>
! Prints the 50 information symbols (CRC first), one line.
program sfox_pack_driver
  use sfox_pack_module, only: sfox_pack_for_state
  use ft8_codec_context, only: get_ft8_codec_state
  use packjt77, only: pack77_state
  implicit none
  type(pack77_state), pointer :: state
  character*120 line
  character*10 ckey
  character*26 ftxt
  character*40 arg
  logical*1 more, send
  integer*1 xin(0:49)
  integer err, i
  call get_command_argument(1, line)
  call get_command_argument(2, ckey)
  call get_command_argument(3, arg); more = arg(1:1) == '1'
  ftxt = ' '
  call get_command_argument(4, ftxt)
  send = len_trim(ftxt) > 0
  state => get_ft8_codec_state()
  call sfox_pack_for_state(state, line, ckey, more, send, ftxt, xin, err)
  if (err /= 0) then
    print '(a,i0)', 'error ', err
  else
    print '(50i4)', (int(xin(i)), i = 0, 49)
  end if
end program
