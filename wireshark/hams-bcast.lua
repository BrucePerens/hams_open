-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Wireshark dissector for everything on UDP 8444: reliable broadcast (hams.com RFC HAM-0006: subscriptions, pushed messages, neighbour
-- frames with link-state, grant and CRL files, router certificates) and the deprecation-list gossip (HAM-0025).
local p = Proto("hambcast", "Hamlink reliable broadcast (HAM-0006)")
local KINDS = {[0]="Hello",[1]="List page",[2]="Head request",[3]="Push",[4]="File request",[5]="File answer",[6]="Certificates"}
local f = {}
local function field(name, kind, label, ...) f[name] = ProtoField[kind]("hambcast." .. name, label, ...) return f[name] end
field("station","string","Sending station"); field("kind","uint8","Frame kind",base.DEC,KINDS); field("root","bytes","Root hash")
field("channel","bytes","Channel identifier"); field("seq","uint64","Sequence"); field("namespace","string","Namespace")
field("name","string","Channel name"); field("issued_at","uint64","Issued at (Unix)"); field("publisher","string","Publisher")
field("file_sha256","bytes","File SHA-256"); field("delta_format","uint8","Delta format",base.DEC,{[0]="whole file or head",[1]="zstd patch-from"})
field("fingerprint","bytes","Signer fingerprint"); field("signature","bytes","Signature"); field("payload","bytes","Payload")
field("text","string","File text"); field("cert","bytes","Certificate (DER)"); field("tag","uint8","Subscription tag",base.DEC,{[1]="SUB",[2]="Cookie"})
field("have_seq","uint64","Sequence held"); field("cookie","bytes","Cookie"); field("gossip","string","Gossip line")
field("document","string","Signed document (decoded from base64)")
p.fields = f
local bad = ProtoExpert.new("hambcast.malformed", "Malformed Hamlink frame", expert.group.MALFORMED, expert.severity.ERROR)
p.experts = {bad}

local function cursor(tvb)
  local c = {pos = 0, tvb = tvb}
  function c:take(n) assert(self.pos + n <= self.tvb:len(), "short") local r = self.tvb(self.pos, n) self.pos = self.pos + n return r end
  function c:uint(n) return self:take(n):uint() end
  function c:left() return self.tvb:len() - self.pos end
  function c:add(t, fld, n) local r = self:take(n) t:add(fld, r) return r end
  function c:str(t, fld) local n = self:uint(2) if n == 0 then return "" end return self:add(t, fld, n):string() end
  return c
end

local function contents(t, range)
  if range:len() == 0 then return end
  if range:raw():find("[^%g%s\128-\255]") then t:add(f.payload, range) else t:add(f.text, range) end
end

local function certs(c, t, count)
  for _ = 1, count do c:add(t, f.cert, c:uint(2)) end
end

local function message(c, t)
  c:add(t, f.channel, 16)
  local ns = c:str(t, f.namespace)
  local name = c:str(t, f.name)
  local seq = c:add(t, f.seq, 8):uint64()
  c:add(t, f.issued_at, 8)
  c:str(t, f.publisher)
  c:add(t, f.file_sha256, 32)
  local fmt = c:add(t, f.delta_format, 1):uint()
  c:add(t, f.fingerprint, 32)
  local n = c:uint(2) if n > 0 then c:add(t, f.signature, n) end
  n = c:uint(4)
  if n > 0 then
    local body = c:take(n)
    if fmt == 0 then contents(t, body) else t:add(f.payload, body) end
  end
  if c:left() > 0 then certs(c, t, c:uint(1)) end
  assert(c:left() == 0, "bytes left over")
  return ns .. "/" .. name .. " seq " .. tostring(seq) .. (n == 0 and " (head)" or "")
end

-- a neighbour frame starts with a length and a callsign
local function is_station(tvb)
  local n = tvb(0, 1):uint()
  if n < 3 or n > 16 or tvb:len() < n + 2 then return false end
  return tvb(1, n):raw():match("^[A-Z0-9/%-]+$") ~= nil and tvb(n + 1, 1):uint() <= 6
end

local function neighbour(c, t)
  local station = c:add(t, f.station, c:uint(1)):string()
  local kind = c:add(t, f.kind, 1):uint()
  local info = station .. ": " .. KINDS[kind]
  if kind == 0 then c:add(t, f.root, 32)
  elseif kind == 1 then
    local count = 0
    while c:left() > 0 do
      local e = t:add(p, c.tvb(c.pos, math.min(24, c:left())), "Entry")
      c:add(e, f.channel, 16) c:add(e, f.seq, 8) count = count + 1
    end
    info = info .. " (" .. count .. ")"
  elseif kind == 2 then c:add(t, f.channel, 16)
  elseif kind == 3 then info = info .. " " .. message(c, t)
  elseif kind == 4 then c:add(t, f.channel, 16) info = info .. " seq " .. tostring(c:add(t, f.seq, 8):uint64())
  elseif kind == 5 then
    c:add(t, f.channel, 16) info = info .. " seq " .. tostring(c:add(t, f.seq, 8):uint64())
    if c:left() > 0 then contents(t, c:take(c:left())) end
  else
    while c:left() > 0 do certs(c, t, 1) end
  end
  assert(c:left() == 0, "bytes left over")
  return info
end

local function gossip(tvb, t)
  local raw, at, first = tvb:raw(), 1, nil
  while at <= #raw do
    local e = raw:find("\n", at, true) or #raw
    local line = raw:sub(at, e):gsub("[\r\n]+$", "")
    if #line > 0 then
      local range = tvb(at - 1, #line)
      local node = t:add(f.gossip, range)
      local kind, from, body = line:match("^(%a+) (%d+) ([%w+/=]+) [%w+/=]+$")
      if kind == "full" or kind == "delta" then
        local ok, doc = pcall(function() return ByteArray.new(body, true):base64_decode():raw() end)
        if ok then node:add(f.document, range, doc) end
        line = kind .. " from " .. from
      end
      first = first or line
    end
    at = e + 1
  end
  return "Gossip: " .. (first or "")
end

function p.dissector(tvb, pinfo, tree)
  local len = tvb:len()
  if len == 0 then return 0 end
  local head = tvb(0, math.min(len, 12)):raw()
  local first = tvb(0, 1):uint()
  local kind
  if head:find("^HAMS%-GOSSIP ") or head:find("^HAMS%-COOKIE ") or head:find("^full %d") or head:find("^delta %d") then kind = "gossip"
  elseif (first == 1 and len == 33) or (first == 2 and len == 25) then kind = "sub"
  elseif is_station(tvb) then kind = "neighbour"
  elseif len >= 111 then kind = "message"
  else return 0 end
  pinfo.cols.protocol = "HAMBCAST"
  local t = tree:add(p, tvb())
  local info
  local ok = pcall(function()
    local c = cursor(tvb)
    if kind == "gossip" then info = gossip(tvb, t)
    elseif kind == "neighbour" then info = neighbour(c, t)
    elseif kind == "message" then info = "Pushed message " .. message(c, t)
    else
      c:add(t, f.tag, 1) c:add(t, f.channel, 16)
      if first == 1 then
        info = "SUB, holding seq " .. tostring(c:add(t, f.have_seq, 8):uint64())
      else info = "Cookie" end
      c:add(t, f.cookie, 8)
    end
  end)
  if not ok then t:add_proto_expert_info(bad) info = "[malformed]" end
  pinfo.cols.info = info
  return len
end

DissectorTable.get("udp.port"):add(8444, p)
