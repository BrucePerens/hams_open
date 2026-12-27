-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Wireshark dissector for QUAC (hams.com RFC HAM-0029), UDP port 8443. Nothing in QUAC is encrypted; this only lays the bytes out.
local p = Proto("hamquac", "QUAC (HAM-0029)")
local VERSION = 0x48414d33
local TYPES = {[0xC0]="Client hello",[0xC1]="Server hello",[0xC5]="Resumed client hello",[0xC6]="Resumed server hello",
               [0x40]="Data (from server)",[0x42]="Data (to server)"}
local RESULTS = {[0]="accepted",[1]="accepted, request not acted on",[2]="certificate wanted",[3]="refused",[4]="answered by a cache"}
local RECORDS = {[0x01]="open",[0x02]="input",[0x03]="resize",[0x04]="interrupt",[0x05]="end of input",[0x06]="identification",
                 [0x81]="accept",[0x82]="refuse",[0x83]="output",[0x84]="error output",[0x85]="exit"}
local f = {}
local function field(name, kind, label, ...) f[name] = ProtoField[kind]("hamquac." .. name, label, ...) return f[name] end
field("type","uint8","Packet type",base.HEX,TYPES); field("version","uint32","Version",base.HEX)
field("dcid","bytes","Destination identifier"); field("scid","bytes","Source identifier")
field("off","uint16","Offset in hello"); field("total","uint16","Hello length"); field("part","bytes","Hello part")
field("callsign","string","Callsign"); field("flags","uint8","Flags",base.HEX); field("key_share","bytes","ECDH key share (P-256)")
field("time","uint32","Time (Unix)"); field("server_name","string","Server name"); field("cert","bytes","Certificate (DER)")
field("cert_fp","bytes","Certificate fingerprint"); field("server_fp","bytes","Server certificate fingerprint")
field("hint","bytes","Manifest hint"); field("request","string","Request"); field("sig","bytes","Signature")
field("result","uint8","Result",base.DEC,RESULTS); field("reason","string","Reason"); field("ticket","bytes","Ticket identifier")
field("minutes","uint16","Ticket lifetime (minutes)"); field("nonce","bytes","Server nonce"); field("tag","bytes","Tag (HMAC)")
field("conn","bytes","Connection identifier"); field("number","uint32","Packet number"); field("frame","uint8","Frame type",base.HEX)
field("stream","uint64","Stream"); field("stream_off","uint64","Stream offset"); field("fin","bool","FIN")
field("data","bytes","Stream data"); field("text","string","Text"); field("class","uint8","Channel class")
field("record","uint8","Session record",base.HEX,RECORDS); field("ack_hi","uint64","Acknowledged high"); field("ack_lo","uint64","Acknowledged low")
field("turn","uint8","Turn",base.DEC,{[0]="answer me",[1]="I have nothing more to send"}); field("challenge","bytes","Path challenge/response")
p.fields = f
local bad = ProtoExpert.new("hamquac.malformed", "Malformed QUAC", expert.group.MALFORMED, expert.severity.ERROR)
p.experts = {bad}

-- a cursor that raises on a read past the end, caught in the dissector
local function cursor(tvb)
  local c = {pos = 0, tvb = tvb}
  function c:take(n) assert(self.pos + n <= self.tvb:len(), "short") local r = self.tvb(self.pos, n) self.pos = self.pos + n return r end
  function c:uint(n) return self:take(n):uint() end
  function c:left() return self.tvb:len() - self.pos end
  function c:add(t, fld, n) local r = self:take(n) t:add(fld, r) return r end
  function c:counted(t, fld, lenbytes)
    local n = self:uint(lenbytes)
    if n == 0 then return "" end
    local r = self:take(n) t:add(fld, r) return r:string()
  end
  function c:varint()
    local first = self.tvb(self.pos, 1):uint()
    local n = 2 ^ bit.rshift(first, 6)
    local r = self:take(n)
    local v = bit.band(first, 0x3f)
    for i = 1, n - 1 do v = v * 256 + r(i, 1):uint() end
    return v, r
  end
  return c
end

local function cert(c, t, full)
  if not full then c:add(t, f.cert_fp, 8) return end
  c:counted(t, f.cert, 2)
  for _ = 1, c:uint(1) do c:counted(t, f.cert, 2) end
end

-- the reassembled hello body
local function hello(ty, tvb, t)
  local c = cursor(tvb)
  local call = c:counted(t, f.callsign, 1)
  if ty == 0xC0 then
    local flags = c:add(t, f.flags, 1):uint()
    c:add(t, f.key_share, 33) c:add(t, f.time, 4)
    local name = c:counted(t, f.server_name, 1)
    cert(c, t, bit.band(flags, 1) ~= 0)
    if bit.band(flags, 2) ~= 0 then c:add(t, f.server_fp, 8) end
    if bit.band(flags, 4) ~= 0 then c:add(t, f.hint, 4) end
    local req = c:counted(t, f.request, 2)
    c:add(t, f.sig, 64)
    return call .. " -> " .. name .. (req ~= "" and "  " .. req:match("^[^\r\n]*") or "")
  elseif ty == 0xC1 then
    local result = c:add(t, f.result, 1):uint()
    if result ~= 2 then
      local flags = c:add(t, f.flags, 1):uint()
      if result ~= 3 then c:add(t, f.key_share, 33) end
      c:add(t, f.time, 4)
      cert(c, t, bit.band(flags, 1) ~= 0)
      if result == 3 then c:counted(t, f.reason, 1) end
      c:add(t, f.sig, 64)
    end
    return call .. ": " .. (RESULTS[result] or "?")
  elseif ty == 0xC5 then
    local flags = c:add(t, f.flags, 1):uint()
    c:add(t, f.ticket, 8) c:add(t, f.time, 4)
    if bit.band(flags, 1) ~= 0 then c:add(t, f.hint, 4) end
    local req = c:counted(t, f.request, 2)
    c:add(t, f.tag, 8)
    return call .. (req ~= "" and "  " .. req:match("^[^\r\n]*") or "")
  end
  local result = c:add(t, f.result, 1):uint()
  if result == 0 then c:add(t, f.nonce, 8) c:add(t, f.tag, 8) return call .. ": resumed" end
  return call .. ": ticket unknown"
end

-- hello reassembly: parts keyed by sender, identifier and type; the result is remembered per frame number for later passes
local parts, done = {}, {}
local sessions = {}  -- streams seen to be text sessions (section 17), by conversation and stream number
function p.init() parts, done, sessions = {}, {}, {} end

local function reassemble(pinfo, key, off, total, bytes)
  local n = pinfo.number
  if pinfo.visited then return done[n] end
  local e = parts[key]
  if not e or e.total ~= total then e = {total = total, got = {}} parts[key] = e end
  e.got[off] = bytes:raw()
  local at, out = 0, {}
  while e.got[at] and at < total do out[#out + 1] = e.got[at] at = at + #e.got[at] end
  if at == total then done[n] = table.concat(out) parts[key] = nil end
  return done[n]
end

local function printable(s) return not s:find("[^%g%s\128-\255]") end

local function session_records(tvb, t)
  local i = 0
  while i + 3 <= tvb:len() do
    local len = tvb(i + 1, 2):uint()
    if i + 3 + len > tvb:len() then break end
    local r = t:add(tvb(i, 3 + len), "Session record: " .. (RECORDS[tvb(i, 1):uint()] or "unknown"))
    r:add(f.record, tvb(i, 1))
    if len > 0 then
      local body = tvb(i + 3, len)
      if printable(body:raw()) then r:add(f.text, body) r:append_text(": " .. body:string()) else r:add(f.data, body) end
    end
    i = i + 3 + len
  end
end

-- the application bytes of a STREAM frame; records that straddle packets are not rejoined
local function stream_data(tvb, t, pinfo, id, off, to_server)
  local key = tostring(pinfo.src) .. tostring(pinfo.dst) .. pinfo.src_port .. id
  local rkey = tostring(pinfo.dst) .. tostring(pinfo.src) .. pinfo.dst_port .. id
  local start = 0
  if off == 0 and tvb:len() >= 1 and tvb(0, 1):uint() <= 3 and tvb(0, 1):uint() >= 1 then
    t:add(f.class, tvb(0, 1)) start = 1
    if to_server and tvb:len() >= 2 and tvb(0, 2):uint() == 0x0200 then
      sessions[key], sessions[rkey], start = true, true, 2
    end
  end
  if start >= tvb:len() then return end
  local rest = tvb(start)
  if sessions[key] then session_records(rest:tvb(), t)
  elseif printable(rest:raw()) then t:add(f.text, rest)
  else t:add(f.data, rest) end
end

local function frames(c, t, pinfo, to_server, names)
  while c:left() > 0 do
    local start = c.pos
    local ty = c:uint(1)
    local sub = t:add(p, c.tvb(start), "Frame")
    sub:add(f.frame, c.tvb(start, 1))
    local name
    if ty == 0x01 then name = "PING"
    elseif ty == 0x02 then
      name = "ACK"
      local hi, hr = c:varint() c:varint()
      local count = c:varint()
      local lo = hi - c:varint()
      sub:add(f.ack_hi, hr, UInt64(hi)) sub:add(f.ack_lo, hr, UInt64(lo))
      for _ = 1, count do
        local h = lo - c:varint() - 2
        lo = h - c:varint()
        sub:add(f.ack_hi, c.tvb(start, c.pos - start), UInt64(h)) sub:add(f.ack_lo, c.tvb(start, c.pos - start), UInt64(lo))
      end
    elseif ty == 0x1a or ty == 0x1b then name = ty == 0x1a and "PATH_CHALLENGE" or "PATH_RESPONSE" c:add(sub, f.challenge, 8)
    elseif ty == 0x20 then name = "TURN" c:add(sub, f.turn, 1)
    elseif ty == 0x22 then name = "TICKET" c:add(sub, f.ticket, 8) c:add(sub, f.minutes, 2)
    elseif ty >= 0x08 and ty <= 0x0f then
      local id, ir = c:varint()
      sub:add(f.stream, ir, UInt64(id))
      local off = 0
      if bit.band(ty, 4) ~= 0 then local v, r = c:varint() off = v sub:add(f.stream_off, r, UInt64(v)) end
      local len = c:left()
      if bit.band(ty, 2) ~= 0 then len = c:varint() end
      sub:add(f.fin, c.tvb(start, 1), bit.band(ty, 1) ~= 0)
      name = "STREAM " .. id .. (bit.band(ty, 1) ~= 0 and " FIN" or "")
      if len > 0 then stream_data(c:take(len):tvb(), sub, pinfo, id, off, to_server) end
    else
      sub:add_proto_expert_info(bad, "Unknown frame type")
      return
    end
    sub:set_len(c.pos - start)
    sub:set_text("Frame: " .. name)
    names[#names + 1] = name
  end
end

function p.dissector(tvb, pinfo, tree)
  if tvb:len() < 5 then return 0 end
  local ty = tvb(0, 1):uint()
  if not TYPES[ty] then return 0 end
  local is_hello = ty >= 0xC0
  if is_hello and tvb(1, 4):uint() ~= VERSION then return 0 end
  if not is_hello and tvb:len() < (ty == 0x42 and 17 or 13) then return 0 end
  pinfo.cols.protocol = "QUAC"
  local t = tree:add(p, tvb())
  local info = TYPES[ty]
  local ok = pcall(function()
    local c = cursor(tvb)
    c:add(t, f.type, 1)
    if is_hello then
      c:add(t, f.version, 4)
      local dl = c:uint(1) local dst = dl > 0 and c:add(t, f.dcid, dl):bytes():tohex() or ""
      local sl = c:uint(1) local src = sl > 0 and c:add(t, f.scid, sl):bytes():tohex() or ""
      local off = c:add(t, f.off, 2):uint()
      local total = c:add(t, f.total, 2):uint()
      assert(off + c:left() <= total, "part does not fit")
      local bytes = c:add(t, f.part, c:left())
      local whole
      if off == 0 and bytes:len() == total then whole = bytes:tvb()
      else
        local key = table.concat({tostring(pinfo.src), pinfo.src_port, tostring(pinfo.dst), ty, dst, src}, "|")
        local s = reassemble(pinfo, key, off, total, bytes)
        if s then whole = ByteArray.new(s, true):tvb("Reassembled hello") end
      end
      if whole then info = info .. ", " .. hello(ty, whole, t:add(p, whole(), TYPES[ty]))
      else info = info .. string.format(" (part at %d of %d)", off, total) end
    else
      local to_server = ty == 0x42
      if to_server then c:add(t, f.conn, 4) end
      local n = c:add(t, f.number, 4):uint()
      local body = cursor(tvb(0, tvb:len() - 8):tvb())
      body.pos = c.pos
      local names = {}
      frames(body, t, pinfo, to_server, names)
      t:add(f.tag, tvb(tvb:len() - 8, 8))
      info = info .. " #" .. n .. ": " .. table.concat(names, ", ")
    end
  end)
  if not ok then t:add_proto_expert_info(bad) info = info .. " [malformed]" end
  pinfo.cols.info = info
  return tvb:len()
end

DissectorTable.get("udp.port"):add(8443, p)
