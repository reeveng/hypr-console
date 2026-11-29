local linking = require("linking-utils")
local log = Log.open_topic("console-balanced-playback")
local settings = Conf.get_section_as_json("console.balanced-playback", Json.Object {}):parse()
local peak = settings["sample-peak"]
local sustained = settings["sustained-level"]
local max_gain = settings["max-gain"] or 1
local noise_floor = settings["noise-floor"] or 0
local full_gain_level = settings["full-gain-level"] or 1
local automatic_setting = "console.balanced-playback.automatic-leveling"
local night_setting = "console.balanced-playback.night-mode"
local output_leveling = "console.balanced-playback.output-leveling"
local night_scale = 0.65
-- Allow a decibel of headroom above the single-source reference.
local mix_headroom = 10 ^ (1 / 20)
local mix_ceiling = peak / math.sqrt(2)
local bands = { "bass", "mid", "treble" }
local function band_setting(band)
  return "console.balanced-playback." .. band
end
-- WirePlumber's configured filter rules allocate their indices from zero.
local stream_graph_param = "audioconvert.filter-graph.100"
local filters = {}
local streams = {}
local stream_graphs = {}
local generation = 0
local app_state = State("console-balanced-playback-apps")
local bypassed_apps = app_state:load()
local meter_plugin = "console-playback-gain"
local runtime = os and os.getenv and os.getenv("XDG_RUNTIME_DIR")
local meter_file = runtime and runtime .. "/" .. meter_plugin .. "/" .. meter_plugin .. ".so"
-- Keep the exported proxy alive for the script's lifetime.
app_metadata = ImplMetadata("console-balanced-playback")

local function app_key(properties)
  for _, field in ipairs { "application.id", "application.name" } do
    local value = properties[field]
    if value and #value > 0 and #value <= 512 then
      local hex = value:gsub(".", function(byte) return string.format("%02x", byte:byte()) end)
      return "app." .. field .. "." .. hex
    end
  end
end

-- The Rust pre-start command publishes the filter shapes through WirePlumber
-- State. Only the channel counts in use are loaded here.
local channel_templates = {}

local function output_controls()
  local enabled = Settings.get_boolean(output_leveling)
  local target = sustained * mix_headroom
  if Settings.get_boolean(night_setting) then
    target = target * night_scale
  end
  -- At fixed gain a full-scale sine stays below the peak stage's bound.
  local values = {
    output_mult = enabled and 1 or 0,
    output_add = enabled and 0 or 0.03,
    sustained_limit = mix_ceiling / target,
  }
  for _, band in ipairs(bands) do
    values[band .. "_gain"] = Settings.get_int(band_setting(band))
  end
  return values
end

local function graph(channels, profile, meter, indexed_gain)
  local shape, values
  if profile == "indexed" or profile == "indexed-night" or profile == "notification" then
    local gain = indexed_gain or 0.5
    if profile == "indexed-night" then
      gain = gain * night_scale
    end
    local first = math.min(gain, 10)
    shape, values = "indexed", { first_gain = first, second_gain = gain / first }
  elseif profile == "output" then
    shape, values = "output", output_controls()
    values.ceiling = mix_ceiling
  else
    local target = profile == "night" and sustained * night_scale or sustained
    shape, values = "stream", { ceiling = peak, sustained_limit = peak / target }
    if profile ~= "call" and max_gain > 1 then
      shape = "boosted"
      local floor = peak / max_gain
      local slope = (peak - floor) / (full_gain_level - noise_floor)
      local extra = floor * 0.20
      local history_scale = extra / (2 * sustained)
      values.gain_floor = floor
      values.boost_scale = -slope / 100
      values.boost_bias = peak + slope * noise_floor
      values.history_scale = history_scale
      values.history_bias = floor - history_scale * peak
      values.history_max = floor + extra
    end
  end
  if meter then
    shape = shape .. "_meter"
    values.meter_low = meter % 65536
    values.meter_high = meter // 65536
  end
  local templates = channel_templates[channels]
      or State("console-playback-graphs-v2-" .. channels):load()
  local template = templates[shape]
  if not template then
    log:warning("missing generated playback graph for " .. shape .. "/" .. channels)
    return nil
  end
  channel_templates[channels] = templates
  local encoded = template:gsub('"%$([a-z_]+)"', function(key)
    return Json.Float(assert(values[key], key)):get_data()
  end)
  return Json.Raw(encoded)
end

local function meter_ready()
  return meter_file and GLib.access(meter_file, "r")
end

local function output_positions(properties)
  local positions = {}
  for position in (properties["audio.position"] or ""):gmatch("[%w_]+") do
    positions[#positions + 1] = position
  end
  if #positions > 0 then
    return positions
  end
  if tonumber(properties["audio.channels"]) == 1 then
    return { "MONO" }
  end
  return { "FL", "FR" }
end

local function playback_channels(node)
  for _, name in ipairs { "Format", "EnumFormat" } do
    for pod in node:iterate_params(name) do
      local format = pod:parse()
      local properties = format and format.properties
      if properties and properties.mediaSubtype == "raw" then
        local channels = properties.channels
        if type(channels) == "table" then
          channels = channels[1]
        end
        if type(channels) == "number" and channels >= 1 and channels <= 64 then
          return channels
        end
      end
    end
  end
end

local function profile_for(entry)
  if not Settings.get_boolean(automatic_setting) or bypassed_apps[entry.app] == "false" then
    return "bypass"
  end
  if entry.role == "notification" or entry.role == "event" then
    return "notification"
  end
  if entry.role == "communication" or entry.role == "phone" then
    return "call"
  end
  local night = Settings.get_boolean(night_setting)
  if entry.indexed_gain then
    return night and "indexed-night" or "indexed"
  end
  return night and "night" or "live"
end

local function stream_change(current, profile, channels, meter)
  if current and current.channels == channels and current.profile == profile and current.meter == meter then
    return nil
  end
  return { channels = channels, profile = profile, meter = meter }
end

local function update_stream(entry)
  local profile = profile_for(entry)
  local channels = profile ~= "bypass" and playback_channels(entry.node) or nil
  local meter = channels and entry.meter and meter_ready() and entry.node["bound-id"] or nil
  local next = stream_change(entry.applied, profile, channels, meter)
  if not next then
    return
  end
  local description = Pod.None()
  if channels then
    local filter
    if profile == "indexed" or profile == "indexed-night" then
      filter = graph(channels, profile, nil, entry.indexed_gain)
    elseif next.meter and profile ~= "notification" then
      filter = graph(channels, profile, next.meter)
    else
      local key = profile .. "/" .. channels
      filter = stream_graphs[key] or graph(channels, profile)
      stream_graphs[key] = filter
    end
    if not filter then return end
    description = filter:get_data()
  end
  -- The stream's channel mixer applies its volume after this graph.
  entry.node:set_param("Props", Pod.Object {
    "Spa:Pod:Object:Param:Props", "Props",
    params = Pod.Struct { stream_graph_param, description },
  })
  entry.applied = next
end

app_metadata:activate(Features.ALL, function(metadata, fault)
  if fault then
    log:warning("could not expose per-app leveling settings: " .. tostring(fault))
    return
  end
  for key, value in pairs(bypassed_apps) do
    metadata:set(0, key, "Spa:String:JSON", value)
  end
  metadata:connect("changed", function(_metadata, subject, key, _type, value)
    if subject ~= 0 or not key or #key > 1050
        or not key:match("^app%.application%.[a-z]+%.[0-9a-f]+$") then
      return
    end
    bypassed_apps[key] = value == "false" and "false" or nil
    app_state:save_after_timeout(bypassed_apps)
    for _, entry in pairs(streams) do
      if entry.app == key then
        update_stream(entry)
      end
    end
  end)
end)

local function update_streams()
  for _, entry in pairs(streams) do
    update_stream(entry)
  end
end
Settings.subscribe(automatic_setting, update_streams)
Settings.subscribe(night_setting, update_streams)

local function is_output(properties)
  return properties["media.class"] == "Audio/Sink"
      and properties["wireplumber.is-fallback"] ~= "true"
      and properties["console.balance.sink"] == nil
      and properties["node.virtual"] ~= "true"
end

local function filter_name(serial)
  return "console.balance." .. serial
end

local function apply_output_controls(entry, values)
  if not entry.capture then return end
  local params = {
    "output-gain:Mult", Pod.Float(values.output_mult),
    "output-gain:Add", Pod.Float(values.output_add),
    "sustained-limit:Mult", Pod.Float(values.sustained_limit),
  }
  for _, band in ipairs(bands) do
    local gain = Pod.Float(values[band .. "_gain"])
    for channel = 1, entry.channels do
      params[#params + 1] = "eq-" .. band .. "-" .. channel .. ":Gain"
      params[#params + 1] = gain
    end
  end
  entry.capture:set_param("Props", Pod.Object {
    "Spa:Pod:Object:Param:Props", "Props",
    params = Pod.Struct(params),
  })
end

local function update_outputs()
  local values = output_controls()
  for _, entry in pairs(filters) do
    apply_output_controls(entry, values)
  end
end

Settings.subscribe(output_leveling, update_outputs)
Settings.subscribe(night_setting, update_outputs)
for _, band in ipairs(bands) do
  Settings.subscribe(band_setting(band), update_outputs)
end

local function create_filter(entry, meter)
  local serial = entry.serial
  local name = filter_name(serial)
  local positions = output_positions(entry.node.properties)
  local filter = graph(#positions, "output", meter)
  if not filter then return end
  entry.channels = #positions
  generation = generation + 1
  entry.generation = tostring(generation)
  local args = Json.Object {
    ["node.name"] = name,
    ["node.description"] = "Balanced Playback",
    ["audio.position"] = Json.Array(positions),
    ["filter.graph"] = filter,
    ["capture.props"] = Json.Object {
      ["node.name"] = name,
      ["media.class"] = "Audio/Sink",
      ["node.virtual"] = true,
      ["priority.session"] = 0,
      ["filter.smart"] = true,
      ["filter.smart.name"] = name,
      ["filter.smart.target"] = Json.Object { ["object.serial"] = serial },
      ["console.balance.sink"] = serial,
      ["console.balance.generation"] = entry.generation,
    },
    ["playback.props"] = Json.Object {
      ["node.name"] = name .. ".output",
      ["target.object"] = serial,
      ["node.passive"] = true,
      ["node.dont-fallback"] = true,
      ["node.dont-move"] = true,
      ["channelmix.normalize"] = true,
      ["resample.quality"] = 10,
      ["state.restore-props"] = false,
      ["state.default-volume"] = 1.0,
      ["media.role"] = "DSP",
      ["console.balance.output"] = serial,
      ["console.balance.generation"] = entry.generation,
    },
  }
  entry.module = LocalModule("libpipewire-module-filter-chain", args:get_data(), {})
end

local function load_filter(entry)
  if meter_ready() then
    create_filter(entry, entry.node["bound-id"])
    if entry.module then
      return
    end
  end
  create_filter(entry)
end

local function retry_filter(entry)
  entry.retry = Core.timeout_add(entry.retry_delay, function()
    entry.retry = nil
    entry.retry_delay = math.min(entry.retry_delay * 2, 30000)
    load_filter(entry)
    if not entry.module then
      retry_filter(entry)
    end
    return false
  end)
end

local function remove_output(serial)
  local entry = filters[serial]
  if not entry then
    return
  end
  filters[serial] = nil
  if entry.retry then
    entry.retry:destroy()
  end
  if entry.module then
    entry.module:unload()
  end
end

local function recover_filter(serial, removed_generation)
  local entry = filters[serial]
  if entry and entry.module and entry.generation == removed_generation then
    local module = entry.module
    entry.module = nil
    entry.capture = nil
    module:unload()
    log:warning(entry.node, "balanced playback filter disappeared; restarting")
    retry_filter(entry)
  end
end

-- Use the output selected by WirePlumber, including an application's explicit
-- choice. The preview and the processor's output leg use that output directly.
SimpleEventHook {
  name = "console/balanced-playback-target",
  after = "linking/get-filter-from-target",
  before = "linking/prepare-link",
  interests = {
    EventInterest { Constraint { "event.type", "=", "select-target" } },
  },
  execute = function(event)
    local _, items, stream, properties, flags, target =
        linking:unwrap_select_target_event(event)
    if not target or properties["media.type"] ~= "Audio" then
      return
    end
    local stream_node = stream:get_associated_proxy("node")
    local target_node = target:get_associated_proxy("node")
    local parent = target_node.properties["console.balance.sink"]
    local direction = properties["item.node.direction"]
    local preview = stream_node.properties["console.balance.preview"] == "true"
    local processor = stream_node.properties["console.balance.output"]
    if parent and (preview or direction == "input") then
      -- A recording of an output should hear the protected mix.
      local output = items:lookup {
        type = "SiLinkable",
        Constraint { "object.serial", "=", parent },
      }
      flags.can_passthrough = false
      event:set_data("target", output)
    elseif direction == "output" and not preview and is_output(target_node.properties) then
      local serial = target_node.properties["object.serial"]
      if processor == serial then
        return
      end
      local filter = items:lookup {
        type = "SiLinkable",
        Constraint { "node.name", "=", filter_name(serial) },
      }
      if filter and linking.canLink(properties, filter)
          and linking.checkPassthroughCompatibility(stream, filter) then
        flags.can_passthrough = false
        event:set_data("target", filter)
      else
        log:debug(stream_node, "balanced playback is unavailable for this output")
        event:set_data("target", nil)
      end
    end
  end,
}:register()

SimpleEventHook {
  name = "console/add-balanced-output",
  interests = {
    EventInterest { Constraint { "event.type", "=", "node-added" } },
  },
  execute = function(event)
    local node = event:get_subject()
    local properties = node.properties
    local parent = properties["console.balance.sink"] or properties["console.balance.output"]
    if parent then
      -- Proxy properties are gone when the removal event is dispatched.
      local added_generation = properties["console.balance.generation"]
      local entry = filters[parent]
      if properties["console.balance.sink"] and entry and entry.generation == added_generation then
        entry.capture = node
        apply_output_controls(entry, output_controls())
      end
      node:connect("pw-proxy-destroyed", function()
        recover_filter(parent, added_generation)
      end)
      return
    end
    if properties["media.class"] == "Stream/Output/Audio"
        and properties["library.name"] == "audioconvert/libspa-audioconvert"
        and properties["console.balance.preview"] ~= "true"
        and properties["media.role"] ~= "DSP" then
      local serial = properties["object.serial"]
      local gain = tonumber(properties["console.balance.indexed-gain"])
      local entry = {
        node = node, app = app_key(properties),
        role = (properties["media.role"] or ""):lower(),
        indexed_gain = gain and gain > 0 and gain <= 24 and gain or nil,
        meter = properties["console.balance.meter-capable"] == "true",
      }
      streams[serial] = entry
      node:connect("pw-proxy-destroyed", function()
        streams[serial] = nil
      end)
      update_stream(entry)
      return
    end
    if not is_output(properties) then
      return
    end
    local serial = properties["object.serial"]
    local entry = { node = node, serial = serial, retry_delay = 1000 }
    filters[serial] = entry
    node:connect("pw-proxy-destroyed", function()
      remove_output(serial)
    end)
    load_filter(entry)
    if not entry.module then
      log:warning(node, "could not start balanced playback; retrying")
      retry_filter(entry)
    end
  end,
}:register()

SimpleEventHook {
  name = "console/balanced-playback-format",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "node-params-changed" },
      Constraint { "event.subject.param-id", "c", "Format", "EnumFormat" },
    },
  },
  execute = function(event)
    local node = event:get_subject()
    local entry = streams[node.properties["object.serial"]]
    if entry then
      update_stream(entry)
    end
  end,
}:register()
