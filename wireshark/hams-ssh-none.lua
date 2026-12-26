-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Wireshark dissector for the hams.com authenticated, unencrypted SSH (RFC HAM-0004), TCP port 2022: cipher "none", MAC hmac-sha2-256.
-- Stock Wireshark takes everything after NEWKEYS for ciphertext. This replaces it on port 2022 and shows the clear bytes. The MAC is not checked.
local p = Proto("hamssh", "SSH without encryption (HAM-0004)")
local MSG = {[1]="DISCONNECT",[2]="IGNORE",[3]="UNIMPLEMENTED",[4]="DEBUG",[5]="SERVICE_REQUEST",[6]="SERVICE_ACCEPT",[7]="EXT_INFO",
  [20]="KEXINIT",[21]="NEWKEYS",[30]="KEX_ECDH_INIT",[31]="KEX_ECDH_REPLY",[50]="USERAUTH_REQUEST",[51]="USERAUTH_FAILURE",
  [52]="USERAUTH_SUCCESS",[53]="USERAUTH_BANNER",[60]="USERAUTH_PK_OK",[80]="GLOBAL_REQUEST",[81]="REQUEST_SUCCESS",[82]="REQUEST_FAILURE",
  [90]="CHANNEL_OPEN",[91]="CHANNEL_OPEN_CONFIRMATION",[92]="CHANNEL_OPEN_FAILURE",[93]="CHANNEL_WINDOW_ADJUST",[94]="CHANNEL_DATA",
  [95]="CHANNEL_EXTENDED_DATA",[96]="CHANNEL_EOF",[97]="CHANNEL_CLOSE",[98]="CHANNEL_REQUEST",[99]="CHANNEL_SUCCESS",[100]="CHANNEL_FAILURE"}
local f_line = ProtoField.string("hamssh.line", "Line (certificate or version)")
local f_len = ProtoField.uint32("hamssh.length", "Packet length")
local f_pad = ProtoField.uint8("hamssh.padding", "Padding length")
local f_msg = ProtoField.uint8("hamssh.message", "Message", base.DEC, MSG)
local f_payload = ProtoField.bytes("hamssh.payload", "Payload")
local f_text = ProtoField.string("hamssh.text", "Text")
local f_mac = ProtoField.bytes("hamssh.mac", "MAC (hmac-sha2-256)")
p.fields = {f_line, f_len, f_pad, f_msg, f_payload, f_text, f_mac}
local stream_field = Field.new("tcp.stream")
local seq_field = Field.new("tcp.seq_raw")
local newkeys = {}  -- per direction: the position of NEWKEYS; every later packet carries a MAC
function p.init() newkeys = {} end

-- the SSH strings (4-byte length) from `at` that are readable text
local function strings(tvb, at, t)
  local out = {}
  while at + 4 <= tvb:len() do
    local n = tvb(at, 4):uint()
    if n > 0 and at + 4 + n <= tvb:len() and not tvb(at + 4, n):raw():find("[^%g%s\128-\255]") then
      t:add(f_text, tvb(at + 4, n)) out[#out + 1] = tvb(at + 4, n):string():sub(1, 60) at = at + 4 + n
    else at = at + 1 end
  end
  return table.concat(out, " | ")
end

function p.dissector(tvb, pinfo, tree)
  pinfo.cols.protocol = "HAM-SSH"
  local key = tostring(stream_field().value) .. ":" .. pinfo.src_port
  -- the position of this segment's first byte; a packet's position is this plus its offset
  local first = seq_field().value
  local at, infos = 0, {}
  while at < tvb:len() do
    local rest = tvb:len() - at
    -- before the first binary packet: certificate lines and the version string, which start with "-", "S" or base64, never a zero byte
    if tvb(at, 1):uint() ~= 0 then
      local nl
      for i = at, tvb:len() - 1 do if tvb(i, 1):uint() == 10 then nl = i break end end
      if not nl then pinfo.desegment_offset, pinfo.desegment_len = at, DESEGMENT_ONE_MORE_SEGMENT break end
      tree:add(p, tvb(at, nl - at + 1)):add(f_line, tvb(at, nl - at + 1))
      local line = tvb(at, nl - at):string():gsub("\r$", "")
      if line:match("^SSH%-") or line:match("^%-%-%-%-%-BEGIN") then infos[#infos + 1] = line end
      at = nl + 1
    else
      if rest < 5 then pinfo.desegment_offset, pinfo.desegment_len = at, DESEGMENT_ONE_MORE_SEGMENT break end
      local len = tvb(at, 4):uint()
      local pos = first + (at)
      local nk = newkeys[key]
      local mac = (nk and ((pos - nk) % 4294967296) > 0 and ((pos - nk) % 4294967296) < 2147483648) and 32 or 0
      local total = 4 + len + mac
      if len < 2 or len > 262144 then tree:add(p, tvb(at)):add(f_payload, tvb(at)) break end
      if rest < total then pinfo.desegment_offset, pinfo.desegment_len = at, total - rest break end
      local t = tree:add(p, tvb(at, total))
      t:add(f_len, tvb(at, 4))
      local pad = tvb(at + 4, 1):uint()
      t:add(f_pad, tvb(at + 4, 1))
      local plen = len - pad - 1
      if plen >= 1 then
        local body = tvb(at + 5, plen)
        local msg = body(0, 1):uint()
        t:add(f_msg, body(0, 1))
        local info = MSG[msg] or ("message " .. msg)
        if plen > 1 then
          t:add(f_payload, body(1))
          if msg ~= 20 and msg ~= 30 and msg ~= 31 then
            local start = (msg >= 91 and msg <= 100) and 5 or 1
            if plen > start then
              local s = strings(body:tvb(), start, t)
              if s ~= "" then info = info .. " " .. s end
            end
          end
        end
        if msg == 21 then newkeys[key] = pos end
        infos[#infos + 1] = info
      end
      if mac > 0 then t:add(f_mac, tvb(at + 4 + len, mac)) end
      at = at + total
    end
  end
  pinfo.cols.info = table.concat(infos, ", ")
  return tvb:len()
end

DissectorTable.get("tcp.port"):add(2022, p)
