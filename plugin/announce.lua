-- Stop announcements: tells Omsi-Hub the duty's stop names (data/announce_want.json), and plays
-- the clip of the next stop on the bus a moment after leaving one (data/announce.json).
local json = require("hubjson")

local M = {}
local asked, sent, wait = nil, nil, nil
local list = { on = false, files = {} }

-- into data/announce.log, beside Omsi-Hub's lines; a line said again and again is written once
local last = nil
local function log(text)
  if text == last then return end
  last = text
  if omsi.files and omsi.files.append then omsi.files.append("announce.log", "plugin: " .. text .. "\n") end
end

local function trim(s) return (tostring(s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end

local function duty()
  return omsi.duty and omsi.duty.get and omsi.duty.get()
end

-- The stops of the trip now are asked for, trip by trip. Never `duty.trip_stops`: openOMSI
-- builds every trip of the duty for each call of it, and a loop over them ran past the 50 ms a
-- call may take, which switches the whole plugin off.
local want, seen = {}, {}
local function add(stops)
  local new = false
  for _, s in ipairs(stops or {}) do
    local n = trim(s.name)
    if n ~= "" and not seen[n] then
      seen[n], new = true, true
      want[#want + 1] = n
    end
  end
  return new
end

local started, list_text = false, nil

-- one job a call: the trip's names asked for, or else the list read
function M.look()
  if not (omsi.files and omsi.files.read and omsi.json and omsi.json.decode) then return end
  if not started then
    started = true
    log("announcement script running; audio.play " .. ((omsi.audio and omsi.audio.play) and "available" or "MISSING"))
  end
  local d = duty()
  if not d then return log("no duty yet: nothing to announce") end
  local key = tostring(d.line) .. "|" .. tostring(d.tour) .. "|" .. tostring(d.trip)
  if key ~= asked and omsi.duty.stops then
    if add(omsi.duty.stops()) then sent = false end
    if #want == 0 then return log("the trip has no stop names") end
    if not sent then
      local ok, why = omsi.files.write("announce_want.json", json.encode({ names = want }))
      if ok ~= true then return log("stop names not written: " .. tostring(why)) end
      log("asked for " .. #want .. " stops (line " .. tostring(d.line) .. ", tour " .. tostring(d.tour) .. ", trip " .. tostring(d.trip) .. ")")
    end
    asked, sent = key, true
    return
  end
  if sent then
    local text = omsi.files.read("announce.json")
    if text and text ~= list_text then
      local ok, v = pcall(omsi.json.decode, text)
      if ok and type(v) == "table" then list, list_text = v, text end
    end
  end
end

-- a stop was left: the next one is said in a moment
function M.depart()
  log("stop left")
  wait = 2
end

function M.tick(dt)
  if not wait then return end
  wait = wait - dt
  if wait > 0 then return end
  wait = nil
  local d = duty()
  local n = d and d.next_stop and trim(d.next_stop.name)
  if not n then return log("no next stop to announce") end
  if not list.on then return log("not played: Omsi-Hub's list is off or not there yet") end
  local file = list.files and list.files[n]
  if not file then return log("no clip for \"" .. n .. "\"") end
  if omsi.audio and omsi.audio.play then
    local id, why = omsi.audio.play(file, { on_bus = true, volume = 1 })
    log(id and ("playing \"" .. n .. "\"") or ("not played: " .. tostring(why)))
  end
end

return M
