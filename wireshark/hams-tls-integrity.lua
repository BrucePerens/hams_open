-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Helper for integrity-only TLS 1.3 (RFC 9150, used by hams.com RFC HAM-0005). Records after the ServerHello are not encrypted, but
-- Wireshark takes them for encrypted ones. This shows their content without any key. It does not check the MAC.
local p = Proto("hamtls", "TLS 1.3 integrity-only payload")
local f_type = ProtoField.uint8("hamtls.content_type", "Inner content type", base.DEC, {[21]="alert",[22]="handshake",[23]="application data"})
local f_data = ProtoField.bytes("hamtls.data", "Clear content")
local f_text = ProtoField.string("hamtls.text", "Clear text")
local f_mac = ProtoField.bytes("hamtls.mac", "MAC")
p.fields = {f_type, f_data, f_text, f_mac}
local suite_field = Field.new("tls.handshake.ciphersuite")
local hstype_field = Field.new("tls.handshake.type")
local stream_field = Field.new("tcp.stream")
local record_field = Field.new("tls.app_data")
local MACLEN = {[0xC0B4] = 32, [0xC0B5] = 48}
local mac_of = {}
function p.init() mac_of = {} end

function p.dissector(_, pinfo, tree)
  local stream = stream_field()
  if not stream then return end
  for _, h in ipairs({hstype_field()}) do
    if h.value == 2 then
      local s = suite_field()
      if s then mac_of[stream.value] = MACLEN[s.value] end
    end
  end
  local mac = mac_of[stream.value]
  if not mac then return end
  for _, rec in ipairs({record_field()}) do
    local r = rec.range
    local n = r:len() - mac
    local last = n - 1
    while last >= 0 and r(last, 1):uint() == 0 do last = last - 1 end  -- padding
    if last >= 0 then
      local t = tree:add(p, r)
      t:add(f_type, r(last, 1))
      if last > 0 then
        local body = r(0, last)
        t:add(f_data, body)
        if r(last, 1):uint() == 23 and not body:raw():find("[^%g%s\128-\255]") then
          t:add(f_text, body)
          pinfo.cols.info:append("  [clear: " .. body:raw():match("^[^\r\n]*"):sub(1, 60) .. "]")
        end
      end
      t:add(f_mac, r(n, mac))
    end
  end
end
register_postdissector(p)
