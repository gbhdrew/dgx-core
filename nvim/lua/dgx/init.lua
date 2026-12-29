-- .dgx files in Neovim: notes, day notes and the planner's files. The
-- planner logic isn't here: dgx-core (the Rust program) does that part.
--
-- - "* " / "** " ... show as bullets: › indented 2 per extra star; lines
--   under a bullet show indented to its text; a line starting with -- goes
--   back to the left edge (display only)
-- - [todo] / [wip] / [done], time budgets ({25m}, {1h30m}), dates, [[note
--   links]], [~/terminal links], URLs, weekdays, paths that exist, and sync
--   ids (~k3f9, dimmed) are highlighted
-- - files open with every bullet folded
-- - lines break at 100 columns as you type
-- - on save, each -- line gets the total of the time budgets after it
--   ("-- / 2h55m", "-- / 1h20m left")
-- - saving calendar.dgx or a day note runs the calendar sync
--
-- README.md lists the keys. Other parts: notes.lua (finding, linking and
-- saving notes), calendar.lua (the month grid), autosave.lua.

local M = {}

local api, fn = vim.api, vim.fn
local uv = vim.uv or vim.loop
local ns = api.nvim_create_namespace('dgx')

-- Where the notes are: $DGX_ROOT, else ~/dgx
M.root = vim.fs.normalize(os.getenv('DGX_ROOT') or '~/dgx')
M.root = uv.fs_realpath(M.root) or M.root

local function root_file(relative)
  return M.root .. '/' .. relative
end

local function exists(path)
  return path and uv.fs_stat(path) ~= nil
end

-- ---------------------------------------------------------------------------
-- lines

--- The stars of a bullet line (a number), 'break' for a line starting
--- with --, or nil.
local function line_kind(line)
  local stars = line:match('^(%*+)')
  if stars then
    local after = line:sub(#stars + 1, #stars + 1)
    if after == '' or after:match('%s') then return #stars end
  end
  if line:sub(1, 2) == '--' then return 'break' end
  return nil
end

--- Seconds, start and end (1-based, inclusive) of the time budget on LINE
--- ({25m}, {1h}, {1h30m}, {1.5h}), or nil.
local function budget(line)
  for s, inner, e in line:gmatch('(){([^{}]*)}()') do
    local text = inner:gsub('%s', '')
    local h, m = text:match('^(%d+%.?%d*)h(%d+%.?%d*)m$')
    if not h then h = text:match('^(%d+%.?%d*)h$') end
    if not h and not m then m = text:match('^(%d+%.?%d*)m$') end
    if h or m then
      local seconds = (tonumber(h) or 0) * 3600 + (tonumber(m) or 0) * 60
      return math.floor(seconds + 0.5), s, e - 1
    end
  end
  return nil
end

--- "todo", "wip" or "done" for a bullet line with one, its start and end.
local function todo_state(line)
  local s, state, e = line:match('^%*+%s+()%[(%a+)%]()')
  if state == 'todo' or state == 'wip' or state == 'done' then
    return state, s, e - 1
  end
  return nil
end

local function has_repeat(line)
  return (' ' .. line .. ' '):match('%s[%.%+]?%+%d+[dwmy]%s') ~= nil
end

-- ---------------------------------------------------------------------------
-- paths

--- {start, end, text} for each path on LINE: ~/, /, ./ or ../ at the line's
--- start or after a space / bracket / quote, without trailing punctuation.
local function path_spans(line)
  local spans = {}
  local i = 1
  while i <= #line do
    local prev = i == 1 and ' ' or line:sub(i - 1, i - 1)
    local token = prev:match('[%s%(%[<"\']') and line:match('^[^%s<>"\'()%[%]]+', i)
    if token and (token == '~' or token:match('^~/') or token:match('^/') or token:match('^%.%.?/')) then
      local trimmed = token:gsub('[.,;:!?]+$', '')
      -- a lone / (or ./, ../) isn't a path; ~ and ~/ are
      local slash = trimmed:find('/', 1, true)
      if trimmed == '~' or trimmed == '~/' or (slash and #trimmed > slash) then
        table.insert(spans, { i, i + #trimmed - 1, trimmed })
      end
      i = i + #token
    else
      i = i + 1
    end
  end
  return spans
end

--- The existing file / folder TEXT names (~ the home folder, ./ and ../
--- from BUF's folder), and a line and column when it ends in :LINE:COL.
local function resolve_path(text, buf)
  local function whole(t)
    local path
    if t:sub(1, 1) == '~' then
      path = uv.os_homedir() .. '/' .. t:sub(2):gsub('^/+', '')
    elseif t:sub(1, 1) == '/' then
      path = t
    else
      path = vim.fs.dirname(api.nvim_buf_get_name(buf)) .. '/' .. t
    end
    path = vim.fs.normalize(path)
    return exists(path) and path or nil
  end
  local path = whole(text)
  if path then return path end
  local name, l, c = text:match('^(.-):(%d+):?(%d*)$')
  if name then
    path = whole(name)
    if path then return path, tonumber(l), tonumber(c) end
  end
  return nil
end

-- ---------------------------------------------------------------------------
-- drawing: bullets, indentation, todo states, budgets, totals, paths

local function mark(buf, row, col, opts)
  pcall(api.nvim_buf_set_extmark, buf, ns, row, col, opts)
end

function M.decorate(buf)
  if not api.nvim_buf_is_valid(buf) then return end
  api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  local lines = api.nvim_buf_get_lines(buf, 0, -1, false)
  local indent = 0
  for i, line in ipairs(lines) do
    local row = i - 1
    local kind = line_kind(line)
    if type(kind) == 'number' then
      -- "**" (2 columns) shows as "  ›" (3): 1 column put before, then
      -- "  ›" drawn over it and the stars
      if kind > 1 then
        mark(buf, row, 0, { virt_text = { { string.rep(' ', kind - 1), 'Normal' } },
                            virt_text_pos = 'inline', right_gravity = false })
      end
      mark(buf, row, 0, { virt_text = { { string.rep(' ', 2 * (kind - 1)) .. '›', 'DgxBullet' } },
                          virt_text_pos = 'overlay', priority = 200 })
      local state, s, e = todo_state(line)
      if state then
        local group = ({ todo = 'DgxTodo', wip = 'DgxWip', done = 'DgxDone' })[state]
        mark(buf, row, s - 1, { end_col = e, hl_group = group, priority = 200 })
      end
      local _, bs, be = budget(line)
      if bs then
        mark(buf, row, bs - 1, { end_col = be, hl_group = 'DgxBudget', priority = 150 })
      end
      indent = 2 * kind
    elseif kind == 'break' then
      local s = line:find('%s+/%s+%d[%dhm]*%s*l?e?f?t?%s*$')
      if s then
        mark(buf, row, s - 1, { end_col = #line, hl_group = 'DgxSectionTotal' })
      end
      indent = 0
    elseif indent > 0 and line ~= '' then
      mark(buf, row, 0, { virt_text = { { string.rep(' ', indent), 'Normal' } },
                          virt_text_pos = 'inline', right_gravity = false })
    end
    for _, span in ipairs(path_spans(line)) do
      if resolve_path(span[3], buf) then
        mark(buf, row, span[1] - 1, { end_col = span[2], hl_group = 'DgxPath' })
      end
    end
  end
end

-- ---------------------------------------------------------------------------
-- folding

function M.foldexpr(lnum)
  local kind = line_kind(fn.getline(lnum))
  if type(kind) == 'number' then return '>' .. kind end
  if kind == 'break' then return '0' end
  return '='
end

--- Works out the folds again, for bullets typed in insert mode: Neovim
--- doesn't update expr folds there. Setting foldmethod does it and keeps
--- open folds open (zx would close them). The cursor's bullet stays open.
local function refresh_folds()
  vim.wo.foldmethod = vim.wo.foldmethod
  vim.cmd('normal! zv')
end

--- The folded bullet's line, highlighted as decorate draws it: the extmarks
--- (todo states, budgets) don't show on a fold's line, so the pieces are
--- given with their highlight groups ({ text, group } chunks).
function M.foldtext()
  local line = fn.getline(vim.v.foldstart)
  local kind = line_kind(line)
  local more = vim.v.foldend > vim.v.foldstart and ' …' or ''
  if type(kind) ~= 'number' then return line .. more end
  local spans = {}
  local state, s, e = todo_state(line)
  if state then
    spans[#spans + 1] = { s, e, ({ todo = 'DgxTodo', wip = 'DgxWip', done = 'DgxDone' })[state] }
  end
  local _, bs, be = budget(line)
  if bs then spans[#spans + 1] = { bs, be, 'DgxBudget' } end
  table.sort(spans, function(x, y) return x[1] < y[1] end)
  local chunks = { { string.rep(' ', 2 * (kind - 1)) .. '›', 'DgxBullet' } }
  local at = kind + 1
  for _, span in ipairs(spans) do
    if span[1] >= at then
      if span[1] > at then chunks[#chunks + 1] = { line:sub(at, span[1] - 1), 'Folded' } end
      chunks[#chunks + 1] = { line:sub(span[1], span[2]), span[3] }
      at = span[2] + 1
    end
  end
  chunks[#chunks + 1] = { line:sub(at) .. more, 'Folded' }
  return chunks
end

--- The last line of the bullet on line L (KIND stars): up to the next
--- bullet of as many stars or fewer, or a -- line.
local function section_end(l, kind)
  local last = fn.line('$')
  for i = l + 1, last do
    local k = line_kind(fn.getline(i))
    if k == 'break' or (type(k) == 'number' and k <= kind) then return i - 1 end
  end
  return last
end

--- Closes the folds of the bullets directly under line L (to SECTION_END).
local function close_children(l, last)
  local i = l + 1
  while i <= last do
    local kind = line_kind(fn.getline(i))
    if type(kind) == 'number' and section_end(i, kind) > i then
      -- :foldclose closes the innermost *open* fold at i: when the child's
      -- own fold is still closed that would be the parent's, folding it back
      if fn.foldclosed(i) == -1 then vim.cmd(i .. 'foldclose') end
      i = section_end(i, kind) + 1
    else
      i = i + 1
    end
  end
end

function M.toggle_fold()
  local l = fn.line('.')
  local kind = line_kind(fn.getline(l))
  if type(kind) ~= 'number' then return end
  local last = section_end(l, kind)
  if last == l then return end
  if fn.foldclosed(l) ~= -1 then
    -- folded -> its children show, folded
    vim.cmd(l .. 'foldopen')
    close_children(l, last)
    return
  end
  for i = l + 1, last do
    if fn.foldclosed(i) ~= -1 then
      -- some still folded -> everything under it shows
      vim.cmd(l .. ',' .. last .. 'foldopen!')
      return
    end
  end
  vim.cmd(l .. 'foldclose')
end

function M.cycle_global()
  local state = vim.b.dgx_global_fold or 'folded'
  if state == 'folded' then
    -- every bullet shows; the innermost bullets' text stays folded
    vim.cmd('normal! zR')
    local last = fn.line('$')
    for i = 1, last do
      local kind = line_kind(fn.getline(i))
      if type(kind) == 'number' then
        local s = section_end(i, kind)
        local leaf = true
        for j = i + 1, s do
          if type(line_kind(fn.getline(j))) == 'number' then leaf = false break end
        end
        if leaf and s > i then vim.cmd(i .. 'foldclose') end
      end
    end
    vim.b.dgx_global_fold = 'contents'
  elseif state == 'contents' then
    vim.cmd('normal! zR')
    vim.b.dgx_global_fold = 'all'
  else
    vim.cmd('normal! zM')
    vim.b.dgx_global_fold = 'folded'
  end
end

-- ---------------------------------------------------------------------------
-- Return

local function slug(name)
  local s = name:lower():gsub('[^a-z0-9]+', '-')
  s = s:gsub('^%-+', ''):gsub('%-+$', '')
  return s
end

--- The note NAME's file: a date's day note,
--- "DATE scratch"'s scratch note, notes/<slug>.dgx, saved/<slug>.dgx; else where a
--- new note goes (notes/<slug>.dgx) and true.
local function note_file(name)
  local trimmed = vim.trim(name)
  if trimmed:match('^%d%d%d%d%-%d%d%-%d%d$') then
    local day = root_file('planner/days/' .. trimmed .. '.dgx')
    if exists(day) then return day end
  end
  local date = trimmed:match('^(%d%d%d%d%-%d%d%-%d%d)%s+scratch$')
  if date and exists(root_file('scratch/' .. date .. '.dgx')) then
    return root_file('scratch/' .. date .. '.dgx')
  end
  local file = slug(trimmed) .. '.dgx'
  for _, dir in ipairs({ 'notes/', 'saved/' }) do
    if exists(root_file(dir .. file)) then return root_file(dir .. file) end
  end
  return root_file('notes/' .. file), true
end

local function open_note(name)
  local path, new = note_file(name)
  if new then
    fn.mkdir(vim.fs.dirname(path), 'p')
    fn.writefile({ vim.trim(name) }, path)
  end
  vim.cmd.edit(fn.fnameescape(path))
end

-- for notes.lua
M.slug, M.note_file, M.open_note = slug, note_file, open_note

local function open_terminal(text, buf)
  local path = resolve_path(text, buf)
  if not path then
    vim.notify('No folder ' .. text, vim.log.levels.WARN)
    return
  end
  if fn.isdirectory(path) == 0 then path = vim.fs.dirname(path) end
  vim.cmd('split')
  vim.cmd('lcd ' .. fn.fnameescape(path))
  vim.cmd('terminal')
end

local function in_span(col, s, e) return col >= s and col <= e end

function M.open_at_point()
  local buf = api.nvim_get_current_buf()
  local line = api.nvim_get_current_line()
  local col = api.nvim_win_get_cursor(0)[2] + 1
  -- [[note link]]
  for s, name, e in line:gmatch('()%[%[([^%[%]]+)%]%]()') do
    if in_span(col, s, e - 1) then return open_note(name) end
  end
  -- [~/dir]: a terminal there
  for s, inner, e in line:gmatch('()%[([^%[%]]+)%]()') do
    if in_span(col, s, e - 1) and line:sub(s - 1, s - 1) ~= '[' and line:sub(e, e) ~= ']'
        and (inner:match('^~?/') or inner:match('^%.%.?/')) then
      return open_terminal(inner, buf)
    end
  end
  -- URL
  for s, url, e in line:gmatch('()(%a+://[^%s<>"\']+)()') do
    url = url:gsub('[.,;:!?)%]]+$', '')
    if in_span(col, s, s + #url - 1) and (url:match('^https?://') or url:match('^file://')) then
      vim.ui.open(url)
      return
    end
  end
  -- a path that exists
  for _, span in ipairs(path_spans(line)) do
    if in_span(col, span[1], span[2]) then
      local path, l, c = resolve_path(span[3], buf)
      if path then
        vim.cmd.edit(fn.fnameescape(path))
        if l then pcall(api.nvim_win_set_cursor, 0, { l, math.max((c or 1) - 1, 0) }) end
        return
      end
    end
  end
  api.nvim_feedkeys(api.nvim_replace_termcodes('<CR>', true, false, true), 'n', false)
end

-- ---------------------------------------------------------------------------
-- todo states

-- (defined below cycle_todo)
local item_label, start_timer, stop_timer, move_repeat

function M.cycle_todo()
  local row = api.nvim_win_get_cursor(0)[1]
  local line = api.nvim_get_current_line()
  local kind = line_kind(line)
  if type(kind) ~= 'number' then
    vim.notify('Not on a bullet line')
    return
  end
  local state = todo_state(line)
  local timed = budget(line) ~= nil
  local new
  if state == nil then new = 'todo'
  elseif state == 'todo' then new = timed and 'wip' or 'done'
  elseif state == 'wip' then new = 'done'
  else new = nil end
  if new == 'done' and has_repeat(line) then
    local result = move_repeat(row, line)
    if result == 'moved' and state == 'wip' then stop_timer(item_label(line)) end
    if result ~= 'undated' then return end
  end
  local stars = line:sub(1, kind)
  local rest = line:sub(kind + 1)
  if state then rest = rest:gsub('^%s+%[%a+%]', '', 1) end
  local updated = stars .. (new and (' [' .. new .. ']') or '') .. rest
  api.nvim_buf_set_lines(0, row - 1, row, false, { updated })
  if new == 'wip' then
    start_timer(budget(line), item_label(line))
  elseif state == 'wip' then
    stop_timer(item_label(line))
  end
end

--- Moves the repeating item LINE, at ROW, to its next date. 'moved', 'failed' (it says why; nothing changed),
--- or 'undated': no date to move, so it becomes [done] like any other.
move_repeat = function(row, line)
  local function failed(why)
    vim.notify('dgx: not moved to its next date: ' .. why, vim.log.levels.WARN)
    return 'failed'
  end
  local core = M.core_binary()
  if not core then return failed('no dgx-core (run install.sh)') end

  -- its date is on the line: change it here, saved like any edit
  local result = vim.system({ core, 'next-repeat', line }, { text = true }):wait()
  if result.code ~= 0 then
    return failed('dgx-core is out of date (run install.sh)')
  end
  local moved, title = result.stdout:match('^(.-)\n(.-)\n')
  if moved then
    api.nvim_buf_set_lines(0, row - 1, row, false, { moved })
    vim.notify('Next: ' .. title)
    return 'moved'
  end

  -- a day note's copy of a calendar item: the date is in calendar.dgx
  local path = uv.fs_realpath(api.nvim_buf_get_name(0)) or ''
  local planner = (uv.fs_realpath(M.root) or M.root) .. '/planner/'
  local in_day_note = path:sub(1, #planner + 5) == planner .. 'days/'
  if not in_day_note or not line:match('%s~[%d%l][%d%l][%d%l][%d%l]%s*$') then return 'undated' end
  local calendar = fn.bufnr(planner .. 'calendar.dgx')
  if calendar > 0 and vim.bo[calendar].modified then
    return failed('calendar.dgx has unsaved edits, save it first')
  end
  -- (noautocmd: tick syncs, so the sync after a save isn't needed)
  local saved, err = pcall(vim.cmd, 'silent noautocmd write')
  if not saved then return failed(tostring(err)) end
  result = vim.system({ core, '--root', M.root, '--wait', '0', 'tick',
                        path:sub(#planner + 1), tostring(row), line }, { text = true }):wait()
  vim.cmd('silent! checktime')
  if result.code == 3 then return failed("Syncthing hasn't caught up, try again in a moment") end
  if result.code ~= 0 then return failed(vim.trim(result.stderr or '')) end
  local next_title = vim.trim(result.stdout or '')
  if next_title ~= '' then vim.notify('Next: ' .. next_title) end
  return 'moved'
end

--- LINE's text without its stars, state, time budget or sync id:
--- what a timer for it is called.
item_label = function(line)
  local text = line:gsub('^%*+%s+', '', 1)
  local state = text:match('^%[(%a+)%]')
  if state == 'todo' or state == 'wip' or state == 'done' then
    text = text:gsub('^%[%a+%]%s*', '', 1)
  end
  text = text:gsub('{([^{}]*)}', function(inner)
    if inner:match('^%s*$') or budget('{' .. inner .. '}') then return '' end
  end)
  text = text:gsub('%s~[%d%l][%d%l][%d%l][%d%l]%s*$', '')
  return vim.trim(text)
end

--- The timer executable: next to dgx-core,
--- else on PATH.
local function timer_binary()
  local core = M.core_binary()
  local sibling = core and fn.fnamemodify(core, ':h') .. '/timer'
  if sibling and fn.executable(sibling) == 1 then return sibling end
  local path = fn.exepath('timer')
  return path ~= '' and path or nil
end

--- Starts a countdown of SECONDS called LABEL. It
--- replaces a running one.
start_timer = function(seconds, label)
  if not seconds or seconds <= 0 then return end
  local timer = timer_binary()
  if not timer then
    vim.notify('dgx: no timer (run install.sh)', vim.log.levels.WARN)
    return
  end
  -- stderr not captured: the countdown keeps it, and Neovim would wait for it
  vim.system({ timer, string.format('%g', seconds / 60), label },
             { text = true, stderr = false },
             vim.schedule_wrap(function(result)
    if result.code == 0 then vim.notify(vim.trim(result.stdout or '')) end
  end))
end

--- Stops the running countdown when it was started for LABEL.
stop_timer = function(label)
  local timer = timer_binary()
  if not timer then return end
  vim.system({ timer, 'cancel', label }, { text = true }, vim.schedule_wrap(function(result)
    if result.code == 0 then vim.notify('Timer stopped: ' .. label) end
  end))
end

-- ---------------------------------------------------------------------------
-- <leader>on: a new [todo] after this bullet and everything under it

function M.new_todo()
  -- up to the bullet the line belongs to; a -- line or the top means none
  local l = fn.line('.')
  local stars
  while l >= 1 do
    local kind = line_kind(fn.getline(l))
    if type(kind) == 'number' then stars = kind break end
    if kind == 'break' then break end
    l = l - 1
  end
  if not stars then
    vim.notify('Not in a list')
    return
  end
  local last = section_end(l, stars)
  -- the section's last line with text
  while last > l and vim.trim(fn.getline(last)) == '' do last = last - 1 end
  vim.cmd(l .. ',' .. last .. 'foldopen!')
  local text = string.rep('*', stars) .. ' [todo] '
  api.nvim_buf_set_lines(0, last, last, false, { text })
  api.nvim_win_set_cursor(0, { last + 1, #text })
  vim.cmd('startinsert!')
end

-- ---------------------------------------------------------------------------
-- > / < in visual mode

local function kind_above(lnum)
  for i = lnum - 1, 1, -1 do
    local kind = line_kind(fn.getline(i))
    if kind then return kind end
  end
  return nil
end

function M.shift_selection(delta)
  local first, last = fn.line('v'), fn.line('.')
  if first > last then first, last = last, first end
  local lines = api.nvim_buf_get_lines(0, first - 1, last, false)
  -- a plain line belongs to the bullet above it, and is left alone
  local owned = type(kind_above(first)) == 'number'
  for i, line in ipairs(lines) do
    local kind = line_kind(line)
    if kind == 'break' or (kind == nil and owned) or vim.trim(line) == '' then
      -- left alone
    elseif delta > 0 then
      lines[i] = (type(kind) == 'number' and '*' or '* ') .. line
    elseif type(kind) == 'number' then
      lines[i] = kind > 1 and line:sub(2) or line:gsub('^%*[ \t]*', '', 1)
    end
    if kind then owned = type(kind) == 'number' end
  end
  api.nvim_buf_set_lines(0, first - 1, last, false, lines)
  api.nvim_feedkeys(api.nvim_replace_termcodes('<Esc>', true, false, true), 'n', false)
end

-- ---------------------------------------------------------------------------
-- g[ / g]: the day before / after

function M.next_day(delta)
  local name = api.nvim_buf_get_name(0)
  local y, m, d = fn.fnamemodify(name, ':t'):match('^(%d%d%d%d)%-(%d%d)%-(%d%d)%.dgx$')
  if not y then
    vim.notify('Not a day note')
    return
  end
  local time = os.time({ year = tonumber(y), month = tonumber(m), day = tonumber(d) + delta, hour = 12 })
  local path = vim.fs.dirname(name) .. '/' .. os.date('%Y-%m-%d', time) .. '.dgx'
  local dir = uv.fs_realpath(vim.fs.dirname(name))
  if dir == uv.fs_realpath(M.root .. '/planner/days') then
    -- the planner's: made and filled in
    M.go_to_day(time)
  elseif dir and dir == uv.fs_realpath(M.root .. '/scratch') then
    -- a scratch note's neighbours open blank when there's none
    vim.cmd.edit(fn.fnameescape(path))
  elseif exists(path) then
    vim.cmd.edit(fn.fnameescape(path))
  else
    vim.notify('No note for ' .. os.date('%A %B %d', time))
  end
end

-- ---------------------------------------------------------------------------
-- section totals: "-- / 2h55m"

local function format_duration(seconds)
  local minutes = math.floor(seconds / 60 + 0.5)
  local h, m = math.floor(minutes / 60), minutes % 60
  if h == 0 then return m .. 'm' end
  if m == 0 then return h .. 'h' end
  return h .. 'h' .. m .. 'm'
end

local function without_total(line)
  for _, pattern in ipairs({ '^(.-)%s+/%s+(%d[%dhm]*)%s+left%s*$', '^(.-)%s+/%s+(%d[%dhm]*)%s*$' }) do
    local base, total = line:match(pattern)
    if base and (total:match('^%d+h$') or total:match('^%d+m$') or total:match('^%d+h%d+m$')) then
      return base
    end
  end
  return line
end

function M.section_totals(buf)
  local lines = api.nvim_buf_get_lines(buf, 0, -1, false)
  local changes = {}
  local break_index, total, done, done_level, todos, unbudgeted = nil, 0, 0, nil, {}, false

  local function close_todos(stars)
    while #todos > 0 and (stars == nil or stars <= todos[#todos][1]) do
      if not table.remove(todos)[2] then unbudgeted = true end
    end
  end
  local function finish()
    if not break_index then return end
    local line = lines[break_index]
    local bare = without_total(line):gsub('%s+$', '')
    local new
    if total == 0 or unbudgeted then
      new = bare
    elseif done == 0 then
      new = bare .. ' / ' .. format_duration(total)
    else
      new = bare .. ' / ' .. format_duration(total - done) .. ' left'
    end
    if new ~= line then changes[break_index] = new end
  end

  for index, line in ipairs(lines) do
    local kind = line_kind(line)
    if kind == 'break' then
      close_todos(nil)
      finish()
      break_index, total, done, done_level, unbudgeted = index, 0, 0, nil, false
    else
      local state = todo_state(line)
      if type(kind) == 'number' then
        close_todos(kind)
        if state then table.insert(todos, { kind, false }) end
        if done_level and kind <= done_level then done_level = nil end
        if not done_level and state == 'done' then done_level = kind end
      end
      local seconds = budget(line)
      if seconds then
        for _, todo in ipairs(todos) do todo[2] = true end
        total = total + seconds
        if done_level then done = done + seconds end
      end
    end
  end
  close_todos(nil)
  finish()

  for index, new in pairs(changes) do
    api.nvim_buf_set_lines(buf, index - 1, index, false, { new })
  end
end

-- ---------------------------------------------------------------------------
-- colors

local function set_highlights()
  local hl = function(name, spec) api.nvim_set_hl(0, name, spec) end
  hl('DgxBullet', { fg = '#e6b450', bold = true })
  hl('DgxTodo', { fg = '#1a1408', bg = '#e6b450', bold = true })
  hl('DgxWip', { fg = '#1a1408', bg = '#59c2ff', bold = true })
  hl('DgxDone', { fg = '#5c6773' })
  hl('DgxBudget', { fg = '#d2a6ff' })
  hl('DgxSectionTotal', { fg = '#d2a6ff' })
  hl('DgxPath', { fg = '#95e6cb', underline = true })
  hl('dgxUrl', { fg = '#5fafff', underline = true })
  hl('dgxWeekday', { fg = '#ff8f40' })
  hl('dgxDate', { fg = '#d2a6ff' })
  hl('dgxNoteLink', { fg = '#59c2ff', underline = true })
  hl('dgxTermLink', { fg = '#aad94c', underline = true })
  hl('dgxSyncId', { fg = '#3e4b59' })
end

-- ---------------------------------------------------------------------------
-- a dgx buffer

-- ---------------------------------------------------------------------------
-- the calendar sync: dgx-core, after saving the calendar or a day note, so a
-- new calendar item gets its ~id and its copy in its day's note, and a copy
-- ticked [done] ticks the calendar item. dgx-core first waits (in the
-- background) for Syncthing to catch up, when the notes are in a folder it
-- syncs.

--- The dgx-core binary: $DGX_CORE, on PATH, or in ~/.local/bin; nil when
--- there's none.
function M.core_binary()
  local own = os.getenv('DGX_CORE')
  for _, path in ipairs({ own or '', fn.exepath('dgx-core'), uv.os_homedir() .. '/.local/bin/dgx-core' }) do
    if path ~= '' and fn.executable(path) == 1 then return path end
  end
  return nil
end

local function planner_file_p(path)
  local planner = M.root .. '/planner/'
  path = uv.fs_realpath(path) or path
  return path == planner .. 'calendar.dgx'
      or (path:sub(1, #planner + 5) == planner .. 'days/' and path:match('/%d%d%d%d%-%d%d%-%d%d%.dgx$') ~= nil)
end

local warned_no_core = false

--- Runs dgx-core sync, then reloads the open planner files it changed
--- (those without unsaved edits; 'autoread' is on for dgx buffers).
local syncing, sync_again = false, false

function M.sync(on_done)
  -- one at a time: a save while one runs gets one more run after it
  if syncing then
    sync_again = true
    return
  end
  local core = M.core_binary()
  if not core then
    if not warned_no_core then
      warned_no_core = true
      vim.notify('dgx: no dgx-core, so the calendar isn\'t synced (run install.sh)',
                 vim.log.levels.WARN)
    end
    return
  end
  syncing = true
  vim.system({ core, '--root', M.root, 'sync' }, { text = true }, vim.schedule_wrap(function(result)
    syncing = false
    if sync_again then
      sync_again = false
      M.sync()
    end
    if result.code == 3 then
      -- dgx-core waited for Syncthing (gate.rs) and it didn't catch up
      vim.notify("dgx: calendar not synced, Syncthing hasn't caught up; the next save syncs it",
                 vim.log.levels.WARN)
    elseif result.code ~= 0 then
      vim.notify('dgx-core sync: ' .. vim.trim(result.stderr or ''), vim.log.levels.WARN)
    end
    vim.cmd('silent! checktime')
    if on_done then on_done(result) end
  end))
end

-- ---------------------------------------------------------------------------
-- <leader>jd / <leader>jc / g[ g]: a day's note, made and filled in by
-- dgx-core prepare first (rhythm items, carry-over, the calendar sync), and
-- the calendar; both run the once-a-month archive of past calendar items
-- (dgx-core clear monthly).
-- A quick look first (--wait 0, ~10 ms when Syncthing is up to date), then
-- the file opens. When Syncthing hasn't caught up, it opens as it is on
-- disk and dgx-core waits in the background, reloading it once done.

--- Runs each of STEPS (dgx-core arguments) in turn while they succeed;
--- ON_DONE(code) with the last exit code. With WAIT false, synchronously
--- with --wait 0; else in the background, waiting for Syncthing.
local function core_steps(core, steps, wait, on_done)
  if not wait then
    local code = 0
    for _, step in ipairs(steps) do
      code = vim.system(vim.list_extend({ core, '--root', M.root, '--wait', '0' }, step)):wait().code
      if code ~= 0 then break end
    end
    return on_done(code)
  end
  local function run(i)
    if i > #steps then return on_done(0) end
    vim.system(vim.list_extend({ core, '--root', M.root }, steps[i]), { text = true },
               vim.schedule_wrap(function(result)
                 if result.code ~= 0 then return on_done(result.code) end
                 run(i + 1)
               end))
  end
  run(1)
end

--- STEPS, then opens PATH: quickly when Syncthing is up to date; else PATH
--- as it is now, and again once the steps have run in the background.
local function open_after(path, steps, what)
  local core = M.core_binary()
  local function open() vim.cmd.edit(fn.fnameescape(path)) end
  if not core then
    if not warned_no_core then
      warned_no_core = true
      vim.notify("dgx: no dgx-core, so " .. what .. " isn't prepared (run install.sh)",
                 vim.log.levels.WARN)
    end
    return open()
  end
  core_steps(core, steps, false, function(code)
    open()
    if code == 0 then return end
    if code ~= 3 then
      return vim.notify('dgx-core failed (exit ' .. code .. ') preparing ' .. what, vim.log.levels.WARN)
    end
    vim.notify('dgx: waiting for Syncthing to catch up before preparing ' .. what)
    core_steps(core, steps, true, function(late)
      if late == 0 then
        vim.cmd('silent! checktime')
        -- a note that didn't exist: its empty buffer takes the new file
        local buf = fn.bufnr(path)
        if buf > 0 and not vim.bo[buf].modified and api.nvim_buf_line_count(buf) <= 1 then
          api.nvim_buf_call(buf, function() vim.cmd('silent! edit') end)
        end
        vim.notify('dgx: ' .. what .. ' prepared')
      elseif late == 3 then
        vim.notify("dgx: Syncthing hasn't caught up, so " .. what .. " is as it was on disk",
                   vim.log.levels.WARN)
      else
        vim.notify('dgx-core failed (exit ' .. late .. ') preparing ' .. what, vim.log.levels.WARN)
      end
    end)
  end)
end

local function day_path(time)
  return M.root .. '/planner/days/' .. os.date('%Y-%m-%d', time) .. '.dgx'
end

--- Opens the note of the day at TIME (os.time), prepared.
function M.go_to_day(time)
  local iso = os.date('%Y-%m-%d', time)
  local steps = { { 'prepare', iso } }
  if iso == os.date('%Y-%m-%d') then
    table.insert(steps, 1, { 'clear', 'monthly' })
  end
  open_after(day_path(time), steps, os.date('%A %d %B', time) .. "'s note")
end

--- <leader>jd: today's note.
function M.go_to_today() M.go_to_day(os.time()) end

--- <leader>sk: today's scratch note, scratch/YYYY-MM-DD.dgx. It starts blank and is only written once
--- you type in it.
function M.go_to_scratch()
  fn.mkdir(M.root .. '/scratch', 'p')
  vim.cmd.edit(fn.fnameescape(M.root .. '/scratch/' .. os.date('%Y-%m-%d') .. '.dgx'))
end

--- <leader>jc: planner/calendar.dgx.
function M.open_calendar()
  open_after(M.root .. '/planner/calendar.dgx', { { 'clear', 'monthly' } }, 'the calendar')
end

local function attach(buf)
  local wo = vim.wo
  wo.foldmethod = 'expr'
  wo.foldexpr = "v:lua.require'dgx'.foldexpr(v:lnum)"
  wo.foldtext = "v:lua.require'dgx'.foldtext()"
  wo.foldlevel = 0
  wo.fillchars = 'fold: '
  local bo = vim.bo[buf]
  bo.textwidth = 100
  bo.comments = ''
  bo.smartindent = false
  -- the sync changes planner files under open buffers
  bo.autoread = true

  local map = function(mode, lhs, rhs, desc)
    vim.keymap.set(mode, lhs, rhs, { buffer = buf, silent = true, desc = desc })
  end
  map('n', '<CR>', M.open_at_point, 'dgx: open the link / path / URL here')
  map('n', '<Tab>', M.toggle_fold, 'dgx: cycle this bullet\'s fold')
  map('n', '<S-Tab>', M.cycle_global, 'dgx: cycle every fold')
  map('n', '<leader>o', function() require('dgx.notes').prefix_hint('o') end,
      'dgx: list the <leader>o keys')
  map('n', '<leader>ot', M.cycle_todo, 'dgx: cycle [todo] / [wip] / [done]')
  map('n', '<leader>on', M.new_todo, 'dgx: new [todo] after this bullet')
  map('n', 'g[', function() M.next_day(-1) end, 'dgx: the day before')
  map('n', 'g]', function() M.next_day(1) end, 'dgx: the day after')
  map('x', '>', function() M.shift_selection(1) end, 'dgx: demote bullets')
  map('x', '<', function() M.shift_selection(-1) end, 'dgx: promote bullets')

  local group = api.nvim_create_augroup('dgx-buffer-' .. buf, { clear = true })
  api.nvim_create_autocmd({ 'TextChanged', 'TextChangedI', 'BufWinEnter' }, {
    group = group, buffer = buf,
    callback = function() M.decorate(buf) end,
  })
  api.nvim_create_autocmd('InsertLeave', {
    group = group, buffer = buf, callback = refresh_folds,
  })
  api.nvim_create_autocmd('BufWritePre', {
    group = group, buffer = buf,
    callback = function() M.section_totals(buf) end,
  })
  if planner_file_p(api.nvim_buf_get_name(buf)) then
    api.nvim_create_autocmd('BufWritePost', {
      group = group, buffer = buf,
      callback = function() M.sync() end,
    })
  end
  M.decorate(buf)
end

function M.setup()
  vim.filetype.add({ extension = { dgx = 'dgx' } })
  set_highlights()
  local group = api.nvim_create_augroup('dgx', { clear = true })
  api.nvim_create_autocmd('ColorScheme', { group = group, callback = set_highlights })
  api.nvim_create_autocmd('FileType', {
    group = group, pattern = 'dgx',
    callback = function(args) attach(args.buf) end,
  })
  -- <leader>jd / <leader>jc, anywhere
  vim.keymap.set('n', '<leader>j', function() require('dgx.notes').prefix_hint('j') end,
                 { silent = true, desc = 'planner: list the <leader>j keys' })
  vim.keymap.set('n', '<leader>jd', M.go_to_today, { silent = true, desc = "dgx: today's note" })
  vim.keymap.set('n', '<leader>jc', M.open_calendar, { silent = true, desc = 'dgx: the calendar' })
  -- <leader>sk, anywhere: today's scratch note
  vim.keymap.set('n', '<leader>sk', M.go_to_scratch, { silent = true, desc = "dgx: today's scratch note" })
  -- <leader>nf and the other note keys, anywhere
  require('dgx.notes').setup()
  -- <leader>ca, the calendar as a month grid (lua/dgx/calendar.lua)
  require('dgx.calendar').setup()
  -- the notes saved on their own (lua/dgx/autosave.lua)
  require('dgx.autosave').setup()
end

return M
