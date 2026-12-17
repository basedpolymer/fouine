--!nonstrict
-- « /f énergie de Gibbs » : les pages, puis les fichiers trouvés par leur nom. Tout passe par la commande `fouine`.

-- Noctalia est lancé par la session : `~/.local/bin` manque souvent à son PATH.
local function program()
  local chosen = noctalia.getConfig("program")
  if chosen == nil or chosen == "" then chosen = "fouine" end
  if string.find(chosen, "/", 1, true) then return noctalia.expandPath(chosen) end
  if noctalia.commandExists(chosen) then return chosen end
  local own = noctalia.expandPath("~/.local/bin/" .. chosen)
  return if noctalia.fileExists(own) then own else nil
end

local function message(query, title, subtitle)
  launcher.setResults(query, { { id = "", title = title, subtitle = subtitle, glyph = "file-search" } })
end

local function split(path)
  local folder, name = string.match(path, "^(.*)/([^/]+)/?$")
  return name or path, folder or ""
end

local function clock(seconds)
  local h, m, s = seconds // 3600, seconds % 3600 // 60, seconds % 60
  return if h > 0 then string.format("%d:%02d:%02d", h, m, s) else string.format("%d:%02d", m, s)
end

-- Ce que `fouine open` attend, une option par ligne : un chemin peut porter n'importe quoi d'autre.
local function pack(...) return table.concat({ ... }, "\n") end

local function rows(found)
  local out = {}
  local function add(row)
    -- Noctalia trie par score : l'ordre de Fouine doit tenir.
    row.score = 1000 - #out
    table.insert(out, row)
  end
  local shown = {}
  for _, hit in found.hits or {} do
    local doc = found.documents[tostring(hit.doc_id)]
    if doc then
      shown[hit.doc_id] = true
      local at = if hit.time_seconds then clock(hit.time_seconds) else noctalia.tr("page", { page = tostring(hit.page_label or hit.page) })
      local open = if hit.time_seconds then pack("--time", hit.time_seconds, hit.doc_id) else pack("--page", hit.page, hit.doc_id)
      add({ id = open, title = split(doc.path) .. " · " .. at, subtitle = (string.gsub(hit.snippet, "%s+", " ")), glyph = "file-text" })
    end
  end
  for _, id in found.name_matches or {} do
    local doc = found.documents[tostring(id)]
    if doc and not shown[id] then
      local name, folder = split(doc.path)
      add({ id = pack(id), title = name, subtitle = folder, glyph = "file" })
    end
  end
  for _, file in found.files or {} do
    add({ id = pack(file.path), title = file.name, subtitle = file.folder, glyph = if file.is_dir then "folder" else "file" })
  end
  return out
end

local function reason(result)
  return (string.gsub(string.gsub(result.stderr or "", "^fouine: ", ""), "%s+$", ""))
end

function onQuery(text)
  local query = string.match(text, "^%s*(.-)%s*$")
  if query == "" then return message(text, noctalia.tr("hint")) end
  local fouine = program()
  if not fouine then return message(text, noctalia.tr("missing")) end
  local asked = { fouine, "search", "--json", "--limit", "12", "--names", "6", "--mark", "none", "--snippet-words", "16", "--", query }
  noctalia.runAsync(asked, function(result)
    if result.exitCode ~= 0 then return message(text, noctalia.tr("failed"), reason(result)) end
    local found = noctalia.json.decode(result.stdout)
    if not found then return message(text, noctalia.tr("failed")) end
    local list = rows(found)
    if #list == 0 then return message(text, noctalia.tr("nothing")) end
    launcher.setResults(text, list)
  end)
end

function onActivate(id)
  local fouine = program()
  if id == "" or not fouine then return end
  local words = string.split(id, "\n")
  local target = table.remove(words)
  local command = { fouine, "open" }
  for _, word in words do table.insert(command, word) end
  table.insert(command, "--")
  table.insert(command, target)
  noctalia.runAsync(command, function(result)
    if result.exitCode ~= 0 then noctalia.notify(noctalia.tr("cannot_open"), reason(result)) end
  end)
end
