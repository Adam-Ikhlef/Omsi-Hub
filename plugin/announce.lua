-- Announcements. Omsi-Hub writes the rules (data/announce_rules.json: when and only if); this
-- decides when one fires and asks for it (data/announce_want.json); Omsi-Hub makes the clip and
-- lists it (data/announce.json); it is played on the bus. The sentences are Omsi-Hub's.
--
-- Never `duty.trip_stops`: openOMSI builds every trip of the duty for each call of it, and a loop
-- over them ran past the 50 ms a call may take, which switches the whole plugin off.
local json = require("hubjson")

local M = {}
local conf = { rules = {}, diverted = {} }
local conf_text, list_text = nil, nil
local list = { on = false, files = {} }
local trip = nil -- the trip now: stops by number, first, last
local items, order, older = {}, {}, {} -- asked for: this trip's, and the ids of the one before
local dirty = false
local queue = {}
local bind -- (the hotkeys, further down)
local clock, busy = 0, 0

-- into data/announce.log, beside Omsi-Hub's lines; a line said again and again is written once
local last_log = nil
local function log(text)
  if text == last_log then return end
  last_log = text
  if omsi.files and omsi.files.append then omsi.files.append("announce.log", "plugin: " .. text .. "\n") end
end

local function trim(s) return (tostring(s or ""):gsub("^%s+", ""):gsub("%s+$", "")) end
local function low(s) return trim(s):lower() end

local function duty()
  return omsi.duty and omsi.duty.get and omsi.duty.get()
end

-- the next stop the bus calls at after `number`
local function following(number)
  for n = number + 1, trip.last do
    if trip.names[n] then return n end
  end
  return number
end

local function matches(rule, number)
  if rule.line ~= "" and low(rule.line) ~= low(trip.line) then return false end
  if rule.stop ~= "" and not low(trip.names[number]):find(low(rule.stop), 1, true) then return false end
  if rule.at == "first" and number ~= trip.first then return false end
  if rule.at == "last" and number ~= trip.last then return false end
  if rule.at == "not_last" and number == trip.last then return false end
  if rule.diversion and not conf.diverted[low(trip.line)] then return false end
  return true
end

-- whether a rule of `trigger` can concern stop `number`
local function reaches(trigger, number)
  if trigger == "trip_start" then return number == trip.first end
  if trigger == "doors_open" or trigger == "doors_close" then return true end
  if trigger == "hotkey" then return false end
  return number > trip.first
end

-- minutes to the last stop by the timetable and how late the bus is now
local function minutes(d)
  local now = omsi.world and omsi.world.time and omsi.world.time()
  if not (now and trip.arrival and d) then return nil end
  local left = (trip.arrival + (tonumber(d.delay) or 0) - now) % 86400
  if left > 43200 then left = 0 end
  return math.floor(left / 60 + 0.5)
end

-- what the rule asks for at stop `number`, its id
local function request(rule, number, d)
  local after = trip.names[following(number)]
  local item = { rule = rule.id, stop = trip.names[number], next = trip.names[number], line = trip.line, to = trip.names[trip.last],
    first = number == trip.first, last = number == trip.last }
  if rule.trigger == "arrive" or rule.trigger == "trip_start" or rule.trigger:find("^doors") then item.next = after end
  if rule.time then item.minutes = minutes(d) end
  local id = table.concat({ item.rule, item.stop, item.next, item.line, item.to, tostring(item.minutes), tostring(item.first), tostring(item.last) }, "|")
  if not items[id] then
    items[id] = item
    order[#order + 1] = id
    dirty = true
  end
  return id
end

local function flush()
  if not dirty or #order == 0 then return end
  local ok, why = omsi.files.write("announce_want.json", json.encode({ order = order, items = items }))
  if ok == true then
    dirty = false
  else
    log("announcements not asked for: " .. tostring(why))
  end
end

local function read_list()
  local text = omsi.files.read("announce.json")
  if text and text ~= list_text then
    local ok, v = pcall(omsi.json.decode, text)
    if ok and type(v) == "table" then list, list_text = v, text end
  end
end

local function fire(trigger, number, pause)
  if not (trip and trip.names[number]) then return end
  local d = duty()
  for _, rule in ipairs(conf.rules) do
    if rule.trigger == trigger and matches(rule, number) then
      queue[#queue + 1] = { id = request(rule, number, d), wait = pause, late = clock + 25, rule = rule.id }
    end
  end
end

-- what can be made ahead: everything without a time in it
local function prefetch()
  for _, rule in ipairs(conf.rules) do
    if not rule.time then
      for number = trip.first, trip.last do
        if trip.names[number] and reaches(rule.trigger, number) and matches(rule, number) then
          request(rule, number)
        end
      end
    end
  end
end

local function learn(d, key)
  local t = { key = key, names = {}, at = {}, done = {}, line = trim(d.line), arrival = d.arrival }
  for i, s in ipairs(omsi.duty.stops() or {}) do
    local n = trim(s.name)
    if n ~= "" and s.stops ~= false then
      local number = s.number or i
      t.names[number] = n
      if s.x and s.y then t.at[number] = { s.x, s.y } end
      t.first, t.last = t.first or number, number
      t.arrival = d.arrival or s.arrival
    end
  end
  if not t.first then return log("the trip has no stop names") end
  -- (the last announcements of the trip before may still be waiting: their clips stay listed)
  local keep, kept = {}, {}
  for _, q in ipairs(queue) do
    if items[q.id] then
      keep[q.id] = items[q.id]
      kept[#kept + 1] = q.id
    end
  end
  items, order, trip = keep, kept, t
  prefetch()
  dirty = true
  log("trip " .. tostring(d.trip) .. " of line " .. t.line .. ": " .. #order .. " announcements to make ahead")
end

local started = false

-- one job a call: the rules read, the trip learnt, the requests written, or the list read
function M.look()
  if not (omsi.files and omsi.files.read and omsi.json and omsi.json.decode) then return end
  if not started then
    started = true
    log("announcement script running; audio.play " .. ((omsi.audio and omsi.audio.play) and "available" or "MISSING"))
  end
  local text = omsi.files.read("announce_rules.json")
  if not text then return log("no rules from Omsi-Hub yet") end
  if text ~= conf_text then
    local ok, v = pcall(omsi.json.decode, text)
    if ok and type(v) == "table" then
      local diverted = {}
      for _, name in ipairs(v.diverted or {}) do diverted[name] = true end
      conf, conf_text = { rules = v.rules or {}, diverted = diverted }, text
      if trip then trip.key = nil end
      bind()
    end
    return
  end
  local d = duty()
  if not (d and omsi.duty.stops) then return log("no duty yet: nothing to announce") end
  local key = tostring(d.line) .. "|" .. tostring(d.tour) .. "|" .. tostring(d.trip)
  if not trip or trip.key ~= key then
    local before = trip
    learn(d, key)
    -- (the rules changed during the trip: what was said stays said)
    if before and before.line == trim(d.line) and before.key == nil and trip then
      trip.introduced, trip.done, trip.gone = before.introduced, before.done, before.gone
    end
    return
  end
  if dirty then return flush() end
  read_list()
end

local function introduce(pause)
  if trip.introduced then return end
  trip.introduced = true
  fire("trip_start", trip.first, pause)
end

-- a stop was reached
function M.arrive(number)
  if not (trip and trip.names[number]) then return end
  log("stop reached: " .. trip.names[number])
  if number == trip.first then
    introduce(1)
  else
    fire("arrive", number, 0.5)
  end
end

-- a stop was left
function M.depart()
  log("stop left")
  local d = duty()
  local next = d and d.next_stop
  if not (trip and next and trip.names[next.number]) then return log("no next stop to announce") end
  trip.gone = true
  if next.number > trip.first then introduce(2) end
  fire("depart", next.number, 2)
end

local function add(rule, number, d, pause)
  queue[#queue + 1] = { id = request(rule, number, d), wait = pause, late = clock + 25, rule = rule.id }
end

-- where stop `number` stands: as the game has it now, else as it was at the trip's start
local function place(d, number)
  local next = d.next_stop
  if next.x and next.y then return next.x, next.y end
  local at = trip.at[number]
  if at then return at[1], at[2] end
end

-- the rules that fire a distance before a stop
local function approach()
  if not (trip and omsi.position) then return end
  local d, x, y
  for _, rule in ipairs(conf.rules) do
    if rule.trigger == "before" then
      d = d or duty()
      local next = d and d.next_stop
      local number = next and next.number
      local mark = number and (rule.id .. "|" .. number)
      if number and trip.names[number] and number > trip.first and not d.at_stop and not trip.done[mark] and matches(rule, number) then
        local sx, sy = place(d, number)
        if not sx then
          trip.done[mark] = true
          log("distance rule: the game gives no position for " .. trip.names[number])
        else
          if not x then x, y = omsi.position() end
          if x then
            local far = math.sqrt((x - sx) ^ 2 + (y - sy) ^ 2)
            -- (once a stop: what the rule measures, for the log)
            if not trip.done["seen " .. mark] then
              trip.done["seen " .. mark] = true
              log(string.format("distance rule: %s is %.0f m away, fires at %d m", trip.names[number], far, tonumber(rule.distance) or 0))
            end
            if far <= (tonumber(rule.distance) or 0) then
              trip.done[mark] = true
              log("distance rule fires for " .. trip.names[number])
              add(rule, number, d, 0)
            end
          end
        end
      end
    end
  end
end

-- the doors opened or shut at a stop
local doors = nil
local function door_rules()
  local wanted = false
  for _, rule in ipairs(conf.rules) do
    if rule.trigger == "doors_open" or rule.trigger == "doors_close" then wanted = true end
  end
  if not (wanted and omsi.bus and omsi.bus.doors_open) then return end
  local open = omsi.bus.doors_open()
  if open == nil then return end
  local was = doors
  doors = open
  if was == nil or was == open then return end
  local d = duty()
  local number = d and d.at_stop and d.next_stop and d.next_stop.number
  if number then fire(open and "doors_open" or "doors_close", number, 0.3) end
end

-- a rule's own keys: about the next stop
local keys = {}
function bind()
  for _, id in ipairs(keys) do
    if omsi.cancel then omsi.cancel(id) end
  end
  keys = {}
  if not (omsi.input and omsi.input.hotkey) then return end
  for _, rule in ipairs(conf.rules) do
    if rule.trigger == "hotkey" and rule.key ~= "" then
      local ok, id = pcall(omsi.input.hotkey, rule.key, function()
        local d = duty()
        local number = d and d.next_stop and d.next_stop.number
        if trip and number and trip.names[number] and matches(rule, number) then add(rule, number, d, 0) end
      end)
      if ok then
        keys[#keys + 1] = id
      else
        log("hotkey not understood: " .. rule.key)
      end
    end
  end
end

function M.tick(dt)
  clock = clock + dt
  if not trip then return end
  -- standing at the first stop before anything else happened
  if not trip.introduced and not trip.gone then
    local d = duty()
    if d and d.at_stop and d.next_stop and d.next_stop.number == trip.first then introduce(1) end
  end
  approach()
  door_rules()
  local head = queue[1]
  if not head then return end
  head.wait = head.wait - dt
  if head.wait > 0 or clock < busy then return end
  if dirty then return flush() end
  local f = list.files and list.files[head.id]
  if not f then
    if clock < head.late then return read_list() end
    table.remove(queue, 1)
    return log("not ready in time: " .. head.id)
  end
  table.remove(queue, 1)
  if f.skip then return end
  if not list.on then return log("not played: announcements are off in Omsi-Hub") end
  if omsi.audio and omsi.audio.play then
    local id, why = omsi.audio.play(f.file, { on_bus = true, volume = tonumber(list.volume) or 1 })
    busy = clock + (tonumber(f.seconds) or 3) + 0.5
    log(id and ("playing " .. head.id) or ("not played: " .. tostring(why)))
  end
end

return M
