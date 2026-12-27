-- Stop announcements: tells Omsi-Hub the duty's stop names (data/announce_want.json), and plays
-- the clip of the next stop on the bus a moment after leaving one (data/announce.json).
local json = require("hubjson")

local M = {}
local asked, sent, wait = nil, nil, nil
local list = { on = false, files = {} }

local function trim(s) return (tostring(s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end

local function duty()
  return omsi.duty and omsi.duty.get and omsi.duty.get()
end

-- the names of every stop of every trip of the duty
local function names(d)
  local out, seen = {}, {}
  local function add(stops)
    for _, s in ipairs(stops or {}) do
      local n = trim(s.name)
      if n ~= "" and not seen[n] then
        seen[n] = true
        out[#out + 1] = n
      end
    end
  end
  if omsi.duty.trip_stops then
    for i = 1, 80 do
      local stops = omsi.duty.trip_stops(i)
      if not stops then break end
      add(stops)
    end
  end
  if d.next_stop then add({ d.next_stop }) end
  return out
end

function M.look()
  if not (omsi.files and omsi.files.read and omsi.json and omsi.json.decode) then return end
  local d = duty()
  if d then
    local key = tostring(d.line) .. "|" .. tostring(d.tour)
    if key ~= asked then
      local want = names(d)
      if #want > 0 and omsi.files.write("announce_want.json", json.encode({ names = want })) == true then
        asked, sent = key, true
      end
    end
  end
  if sent then
    local text = omsi.files.read("announce.json")
    local ok, v = pcall(omsi.json.decode, text or "")
    if ok and type(v) == "table" then list = v end
  end
end

-- a stop was left: the next one is said in a moment
function M.depart()
  wait = 2
end

function M.tick(dt)
  if not wait then return end
  wait = wait - dt
  if wait > 0 then return end
  wait = nil
  local d = duty()
  local n = d and d.next_stop and trim(d.next_stop.name)
  local file = n and list.on and list.files and list.files[n]
  if file and omsi.audio and omsi.audio.play then
    omsi.audio.play(file, { on_bus = true, volume = 1 })
  end
end

return M
