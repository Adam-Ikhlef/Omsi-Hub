-- Stop announcements: tells Omsi-Hub the sentences of the trip (data/announce_want.json), and plays
-- the clips on the bus (data/announce.json): the line, the next stop, the stop reached.
local json = require("hubjson")

local M = {}
local asked, sent = nil, nil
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

-- The clips are asked for by their whole sentence, so the wording is all here. The stops are the
-- trip's now, trip by trip. Never `duty.trip_stops`: openOMSI builds every trip of the duty for
-- each call of it, and a loop over them ran past the 50 ms a call may take, which switches the
-- whole plugin off.
local want, seen, parts = {}, {}, {}
local trip = nil -- { key, names = by stop number, first, last, introduced }

local function say_next(name, last)
  if last then return "Next stop: " .. name .. ", where this bus terminates." end
  return "Next stop: " .. name .. "."
end
local function say_here(name, last)
  if last then return name .. ". This bus terminates here. All change, please." end
  return "This is " .. name .. "."
end
local function say_line(line, to)
  return "This is line " .. line .. ", to " .. to .. "."
end

-- the trip of the duty now, and its sentences added to what is wanted; true when one is new
local function learn(d, key)
  local t = { key = key, names = {} }
  for i, s in ipairs(omsi.duty.stops() or {}) do
    local n = trim(s.name)
    if n ~= "" and s.stops ~= false then
      local number = s.number or i
      t.names[number] = n
      t.first, t.last = t.first or number, number
    end
  end
  if not t.first then return nil end
  t.line = trim(d.line)
  trip = t
  local new = false
  local function add(text, kind, stop)
    if not seen[text] then
      parts[text] = { kind = kind, stop = stop, line = t.line }
      seen[text], new = true, true
      want[#want + 1] = text
    end
  end
  add(say_line(t.line, t.names[t.last]), "line", t.names[t.last])
  for number = t.first, t.last do
    local n = t.names[number]
    if n then
      if number ~= t.first then
        add(say_next(n, number == t.last), number == t.last and "next_last" or "next", n)
        add(say_here(n, number == t.last), number == t.last and "here_last" or "here", n)
      end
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
    local new = learn(d, key)
    if new == nil then return log("the trip has no stop names") end
    if new then sent = false end
    if not sent then
      local ok, why = omsi.files.write("announce_want.json", json.encode({ names = want, parts = parts }))
      if ok ~= true then return log("sentences not written: " .. tostring(why)) end
      log("asked for " .. #want .. " sentences (line " .. tostring(d.line) .. ", tour " .. tostring(d.tour) .. ", trip " .. tostring(d.trip) .. ")")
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

-- what is to be said, in order, each after its pause
local queue = {}

local function clip(text)
  return list.on and list.files and list.files[text]
end

local function queued(text, pause)
  queue[#queue + 1] = { text = text, wait = pause }
end

local function introduce(pause)
  local text = say_line(trip.line, trip.names[trip.last])
  -- (not ready yet: tried again at the next chance)
  if not clip(text) then return false end
  trip.introduced = true
  queued(text, pause)
  return true
end

-- a stop was reached: at the first one the line and where it goes, else the stop's name
function M.arrive(number)
  if not (trip and trip.names[number]) then return end
  log("stop reached: " .. trip.names[number])
  if number == trip.first then
    if not trip.introduced then introduce(1) end
  else
    queued(say_here(trip.names[number], number == trip.last), 0.5)
  end
end

-- a stop was left: the next one is said in a moment
function M.depart()
  log("stop left")
  queue = {}
  local d = duty()
  local next = d and d.next_stop
  if not (trip and next and trip.names[next.number]) then return log("no next stop to announce") end
  local pause = 2
  -- (the line not said at the first stop: said now, and the stop after it)
  if not trip.introduced and next.number > trip.first and introduce(2) then pause = 5 end
  queued(say_next(trip.names[next.number], next.number == trip.last), pause)
end

function M.tick(dt)
  local item = queue[1]
  if not item then
    -- standing at the first stop before anything else happened
    if trip and not trip.introduced then
      local d = duty()
      if d and d.at_stop and d.next_stop and d.next_stop.number == trip.first then introduce(1) end
    end
    return
  end
  item.wait = item.wait - dt
  if item.wait > 0 then return end
  table.remove(queue, 1)
  if not list.on then return log("not played: Omsi-Hub's list is off or not there yet") end
  local file = clip(item.text)
  if not file then return log("no clip for \"" .. item.text .. "\"") end
  if omsi.audio and omsi.audio.play then
    local id, why = omsi.audio.play(file, { on_bus = true, volume = tonumber(list.volume) or 1 })
    log(id and ("playing \"" .. item.text .. "\"") or ("not played: " .. tostring(why)))
  end
end

return M
