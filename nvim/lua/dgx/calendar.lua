-- The calendar as text (<leader>ca): a month grid of everything dated in
-- planner/calendar.dgx, then the selected day's items in full. Deadlines
-- (due:) red, [done] grey with a ✓, "bday" green, repeats grey, ranges as
-- pink bars across their days. The items come from dgx-core
-- (`dgx-core calendar FROM TO`, src/calendar.rs). Read-only: edit
-- calendar.dgx itself (<leader>jc). It redraws when calendar.dgx is saved.
--
-- <leader>to (M.add) adds to calendar.dgx: pick a day here, then type the item,
-- with a time if any (dinner 6pm). dgx-core adds it under "scheduled" and
-- syncs it into the day's note (`dgx-core add`, src/add.rs).
--
-- Keys:
--   h j k l, arrows   move the selected day (reversed)
--   Return            open the selected day's note (picking a day: pick it)
--   H / L             previous / next month
--   t                 today
--   g                 redraw
--   q, Escape         close: back to the buffer it was opened from

local M = {}
local api, fn = vim.api, vim.fn

M.day_section = 5 -- lines kept below the grid for the selected day
M.min_cell = 8 -- the narrowest a day's column gets

local MONTHS = { 'January', 'February', 'March', 'April', 'May', 'June', 'July', 'August',
                 'September', 'October', 'November', 'December' }
-- 0 is monday, as dgx-core's day numbers have it
local WEEKDAYS = { [0] = 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday' }

local ns = api.nvim_create_namespace('dgx-calendar')
local state = nil -- { buf, from, year, month, selected, data, pick }

-- ---------------------------------------------------------------------------
-- day numbers: days since 1900-01-01, as dgx-core's (src/date.rs)

local EPOCH_1970 = 25567

local function day_number(y, m, d)
  -- Howard Hinnant's days_from_civil
  y = m <= 2 and y - 1 or y
  local era = math.floor(y / 400)
  local yoe = y - era * 400
  local mp = (m + 9) % 12
  local doy = math.floor((153 * mp + 2) / 5) + d - 1
  local doe = yoe * 365 + math.floor(yoe / 4) - math.floor(yoe / 100) + doy
  return era * 146097 + doe - 719468 + EPOCH_1970
end

local function decode(n)
  local z = n - EPOCH_1970 + 719468
  local era = math.floor(z / 146097)
  local doe = z - era * 146097
  local yoe = math.floor((doe - math.floor(doe / 1460) + math.floor(doe / 36524) - math.floor(doe / 146096)) / 365)
  local doy = doe - (365 * yoe + math.floor(yoe / 4) - math.floor(yoe / 100))
  local mp = math.floor((5 * doy + 2) / 153)
  local d = doy - math.floor((153 * mp + 2) / 5) + 1
  local m = mp < 10 and mp + 3 or mp - 9
  return yoe + era * 400 + (m <= 2 and 1 or 0), m, d
end

local function weekday(n) return n % 7 end

local function iso(n) return string.format('%04d-%02d-%02d', decode(n)) end

local function today()
  local t = os.date('*t')
  return day_number(t.year, t.month, t.day)
end

--- The sunday on or before the month's 1st: the grid is 6 weeks from it.
local function grid_start(year, month)
  local first = day_number(year, month, 1)
  return first - (weekday(first) + 1) % 7
end

-- ---------------------------------------------------------------------------
-- items

local function done(item) return item.state == 'done' end

local function item_group(item)
  if done(item) then return 'DgxCalDone'
  elseif item.kind == 'due' then return 'DgxCalDue'
  elseif item.text:lower():find('bday', 1, true) then return 'DgxCalBday'
  elseif item['repeat'] then return 'DgxCalRepeat'
  elseif item.span > 0 then return 'DgxCalRangeText'
  end
end

local function without_link_brackets(text)
  return (text:gsub('%[%[', ''):gsub('%]%]', ''))
end

--- "✓ due text": the item's text with its marks, without its time.
local function item_label(item)
  return (done(item) and '✓ ' or '') .. (item.kind == 'due' and 'due ' or '')
      .. without_link_brackets(item.text)
end

local function day_items(day, shown)
  return vim.tbl_filter(function(i) return i.day == day and i.span == 0 end, shown)
end

local function items_touching(day, shown)
  return vim.tbl_filter(function(i) return i.day <= day and day <= i.day + i.span end, shown)
end

--- {item, lane, from, to} for each range covering part of the week from
--- WEEK_START; FROM and TO are weekdays (0 is WEEK_START). Each range gets
--- the lowest lane free for those days.
local function week_bars(week_start, shown)
  local ranges = vim.tbl_filter(function(i)
    return i.span > 0 and i.day <= week_start + 6 and i.day + i.span >= week_start
  end, shown)
  -- stable, by date
  for k, i in ipairs(ranges) do i._k = k end
  table.sort(ranges, function(a, b)
    if a.day ~= b.day then return a.day < b.day end
    return a._k < b._k
  end)
  local bars, lane_ends = {}, {}
  for _, item in ipairs(ranges) do
    local from = math.max(0, item.day - week_start)
    local to = math.min(6, item.day + item.span - week_start)
    local lane
    for l, e in ipairs(lane_ends) do
      if e < from then lane = l break end
    end
    lane = lane or #lane_ends + 1
    lane_ends[lane] = to
    table.insert(bars, { item = item, lane = lane, from = from, to = to })
  end
  return bars, #lane_ends
end

-- ---------------------------------------------------------------------------
-- drawing: lines, and highlights as {line, start, end, group}

local lines, marks

local function put(text, group)
  local l = #lines
  local start = #lines[l]
  lines[l] = lines[l] .. text
  if group then table.insert(marks, { l - 1, start, #lines[l], group }) end
end

local function newline() table.insert(lines, '') end

--- TEXT cut or padded to WIDTH columns; a cut ends with ….
local function fit(text, width)
  if fn.strdisplaywidth(text) <= width then
    return text .. string.rep(' ', width - fn.strdisplaywidth(text))
  end
  local out, used = '', 0
  for k = 0, fn.strchars(text) - 1 do
    local c = fn.strcharpart(text, k, 1)
    local w = fn.strdisplaywidth(c)
    if used + w > width - 1 then break end
    out, used = out .. c, used + w
  end
  return out .. '…' .. string.rep(' ', width - used - 1)
end

local function border_line(cell, left, middle, right)
  local parts = { left }
  for i = 0, 6 do
    table.insert(parts, string.rep('─', cell))
    table.insert(parts, i == 6 and right or middle)
  end
  put(table.concat(parts), 'DgxCalBorder')
  newline()
end

local function cell_text(text, cell, group)
  put(fit(text, cell), group)
  put('│', 'DgxCalBorder')
end

local function item_cell(item, cell)
  local time, label, group = item.time, item_label(item), item_group(item)
  if time and #time + 1 < cell and group ~= 'DgxCalDone' and group ~= 'DgxCalRepeat' then
    put(time, 'DgxCalTime')
    put(fit(' ' .. label, cell - #time), group)
  else
    put(fit((time and time .. ' ' or '') .. label, cell), group)
  end
  put('│', 'DgxCalBorder')
end

--- One week of the grid, ROWS lines under the day numbers: range bars,
--- then single-day items. Returns {line, col} of the selected day's number
--- when it's in this week.
local function draw_week(week_start, month, shown, cell, rows, selected, now)
  local bars, lanes = week_bars(week_start, shown)
  local days = {}
  for i = 0, 6 do days[i] = day_items(week_start + i, shown) end
  local found
  -- the day numbers
  put('│', 'DgxCalBorder')
  for i = 0, 6 do
    local day = week_start + i
    local _, m, d = decode(day)
    if day == selected then found = { #lines, #lines[#lines] } end
    local group = (day == selected and 'DgxCalSelected') or (day == now and 'DgxCalToday')
        or (m ~= month and 'DgxCalOther') or (day < now and 'DgxCalPast') or nil
    cell_text(d .. (day == now and ' today' or ''), cell, group)
  end
  newline()
  -- ranges: a line per lane, a bar across the days each covers
  for lane = 1, lanes do
    put('│', 'DgxCalBorder')
    local day = 0
    while day < 7 do
      local bar
      for _, b in ipairs(bars) do
        if b.lane == lane and b.from == day then bar = b break end
      end
      if bar then
        local item = bar.item
        local width = (bar.to - bar.from + 1) * (cell + 1) - 1
        put(fit(' ' .. (done(item) and '✓ ' or '') .. (item.time and item.time .. ' ' or '')
                .. without_link_brackets(item.text), width), 'DgxCalRange')
        put('│', 'DgxCalBorder')
        day = bar.to + 1
      else
        cell_text('', cell)
        day = day + 1
      end
    end
    newline()
  end
  -- single-day items, in the rows the bars leave
  local count_lines = rows - lanes
  for line = 0, count_lines - 1 do
    put('│', 'DgxCalBorder')
    for i = 0, 6 do
      local items = days[i]
      if line == count_lines - 1 and #items > count_lines then
        cell_text('+' .. (#items - line) .. ' more', cell, 'DgxCalHint')
      elseif line < #items then
        item_cell(items[line + 1], cell)
      else
        cell_text('', cell)
      end
    end
    newline()
  end
  return found
end

local function short(name) return name:sub(1, 3) end

--- "Sat 19", or "Sat 19 – Mon 21 Dec" for a range.
local function date_label(day, span)
  local _, m, d = decode(day)
  local text = short(WEEKDAYS[weekday(day)]) .. ' ' .. d
  if span and span > 0 then
    local e = day + span
    local _, em, ed = decode(e)
    text = text .. ' – ' .. short(WEEKDAYS[weekday(e)]) .. ' ' .. ed
        .. (em ~= m and ' ' .. short(MONTHS[em]) or '')
  end
  return text
end

local function item_line(item, with_date)
  put('  ')
  if with_date then put(fit(date_label(item.day, item.span), 20), 'DgxCalHint') end
  if item.time then put(item.time .. ' ', 'DgxCalTime') end
  put(item_label(item), item_group(item))
  if #item.context > 0 then
    put('  › ' .. table.concat(item.context, ' › '), 'DgxCalContext')
  end
  newline()
end

--- The calendar's lines and highlights for a WIDTH x HEIGHT window, and
--- {line, col} of the selected day. Every week is the same height: the
--- grid fills the window above the selected day's section, and grows
--- (to scroll) when a week's range bars need more.
local function draw(width, height)
  lines, marks = { '' }, {}
  local s = state
  local now = s.data.today
  local cell = math.max(M.min_cell, math.floor((width - 1) / 7) - 1)
  local start = grid_start(s.year, s.month)
  -- 2 lines of title and weekdays, 7 borders, 6 rows of day numbers
  local rows = math.floor((height - 2 - 7 - 6 - M.day_section) / 6)
  for week = 0, 5 do
    local _, lanes = week_bars(start + 7 * week, s.data.shown)
    rows = math.max(rows, lanes + 1)
  end
  put('‹ ' .. MONTHS[s.month] .. ' ' .. s.year .. ' ›', 'DgxCalTitle')
  put('   ' .. (s.pick and s.pick.prompt .. ': ' or '') .. 'h j k l day · Return '
      .. (s.pick and 'pick' or 'open') .. ' · H L month · t today · q close', 'DgxCalHint')
  newline()
  -- weekday names, sunday first
  put(' ')
  for k = 0, 6 do
    put(fit(short(WEEKDAYS[(k + 6) % 7]), cell + 1), 'DgxCalWeekday')
  end
  newline()
  border_line(cell, '┌', '┬', '┐')
  local found
  for week = 0, 5 do
    found = draw_week(start + 7 * week, s.month, s.data.shown, cell, rows, s.selected, now) or found
    if week == 5 then border_line(cell, '└', '┴', '┘') else border_line(cell, '├', '┼', '┤') end
  end
  -- the selected day, in full
  newline()
  local _, sm, sd = decode(s.selected)
  put(WEEKDAYS[weekday(s.selected)] .. ', ' .. MONTHS[sm] .. ' ' .. sd, 'DgxCalTitle')
  newline()
  local on_day = items_touching(s.selected, s.data.shown)
  if #on_day == 0 then
    put('  Nothing on this day', 'DgxCalHint')
    newline()
  end
  for _, item in ipairs(on_day) do item_line(item, false) end
  if lines[#lines] == '' then table.remove(lines) end
  return lines, marks, found
end

-- ---------------------------------------------------------------------------
-- the buffer

--- Reads the items for the month shown from dgx-core.
local function load()
  local core = require('dgx').core_binary()
  if not core then
    vim.notify('dgx: the calendar needs dgx-core (run install.sh)', vim.log.levels.WARN)
    return false
  end
  local start = grid_start(state.year, state.month)
  local result = vim.system({ core, '--root', require('dgx').root, 'calendar', iso(start), iso(start + 42) },
                            { text = true }):wait()
  if result.code ~= 0 then
    vim.notify('dgx-core calendar: ' .. vim.trim(result.stderr or ''), vim.log.levels.WARN)
    return false
  end
  state.data = vim.json.decode(result.stdout, { luanil = { object = true, array = true } })
  for _, item in ipairs(state.data.shown) do item.context = item.context or {} end
  return true
end

local function render()
  if not state or not api.nvim_buf_is_valid(state.buf) then return end
  local buf = state.buf
  local win = fn.bufwinid(buf)
  local width = win ~= -1 and api.nvim_win_get_width(win) or vim.o.columns
  local height = win ~= -1 and api.nvim_win_get_height(win) or vim.o.lines
  local text, highlights, found = draw(width, height)
  vim.bo[buf].modifiable = true
  api.nvim_buf_set_lines(buf, 0, -1, false, text)
  vim.bo[buf].modifiable = false
  vim.bo[buf].modified = false
  api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  for _, h in ipairs(highlights) do
    api.nvim_buf_set_extmark(buf, ns, h[1], h[2], { end_col = h[3], hl_group = h[4] })
  end
  if win ~= -1 then
    -- the month's title in view, the cursor on the selected day
    api.nvim_win_call(win, function() fn.winrestview({ topline = 1 }) end)
    if found then api.nvim_win_set_cursor(win, found) end
  end
end

--- Selects DAY, switching to its month (and reading its items) when it's
--- in another one.
local function show(day)
  local y, m = decode(day)
  local reload = y ~= state.year or m ~= state.month
  state.selected, state.year, state.month = day, y, m
  if reload and not load() then return end
  render()
end

--- The month MONTHS away, on the same day of the month (or its last).
local function shift(months)
  local index = state.year * 12 + state.month - 1 + months
  local first = day_number(math.floor(index / 12), index % 12 + 1, 1)
  local next = day_number(math.floor((index + 1) / 12), (index + 1) % 12 + 1, 1)
  local _, _, d = decode(state.selected)
  show(first + math.min(d - 1, next - first - 1))
end

local function close()
  if state then state.pick = nil end
  local from = state and state.from
  if from and api.nvim_buf_is_valid(from) then
    api.nvim_set_current_buf(from)
  elseif #fn.getbufinfo({ buflisted = 1 }) > 0 then
    vim.cmd('silent! bprevious')
  end
end

--- Closes the calendar, then opens the selected day's note, or while
--- picking a day, calls the pick's function with it.
local function open_selected()
  local day, pick = state.selected, state.pick
  close()
  if pick then return pick.f(day) end
  local y, m, d = decode(day)
  require('dgx').go_to_day(os.time({ year = y, month = m, day = d, hour = 12 }))
end

local function set_highlights()
  local set = function(name, spec)
    spec.default = true
    api.nvim_set_hl(0, name, spec)
  end
  set('DgxCalBorder', { fg = '#3d424d' })
  set('DgxCalTitle', { fg = '#e6b450', bold = true })
  set('DgxCalHint', { fg = '#5c6773' })
  set('DgxCalWeekday', { fg = '#5c6773' })
  set('DgxCalOther', { fg = '#3d424d' })
  set('DgxCalPast', { fg = '#5c6773' })
  set('DgxCalToday', { fg = '#e6b450', bold = true })
  set('DgxCalSelected', { reverse = true, bold = true })
  set('DgxCalTime', { fg = '#d2a6ff' })
  set('DgxCalRepeat', { fg = '#7f8590' })
  set('DgxCalBday', { fg = '#aad94c' })
  set('DgxCalDone', { fg = '#5c6773' })
  set('DgxCalDue', { fg = '#f07178' })
  set('DgxCalRange', { fg = '#0b0e14', bg = '#e07ad8' })
  set('DgxCalRangeText', { fg = '#e07ad8' })
  set('DgxCalMonth', { fg = '#ff8f40', bold = true })
  set('DgxCalContext', { fg = '#5c6773' })
end

local function make_buffer()
  local buf = api.nvim_create_buf(false, true)
  api.nvim_buf_set_name(buf, '*calendar*')
  vim.bo[buf].bufhidden = 'wipe'
  vim.bo[buf].modifiable = false
  vim.bo[buf].filetype = 'dgx-calendar'
  local function map(keys, f)
    for _, k in ipairs(keys) do
      vim.keymap.set('n', k, f, { buffer = buf, silent = true, nowait = true })
    end
  end
  map({ 'h', '<Left>' }, function() show(state.selected - 1) end)
  map({ 'l', '<Right>' }, function() show(state.selected + 1) end)
  map({ 'k', '<Up>' }, function() show(state.selected - 7) end)
  map({ 'j', '<Down>' }, function() show(state.selected + 7) end)
  map({ 'H' }, function() shift(-1) end)
  map({ 'L' }, function() shift(1) end)
  map({ 't' }, function() show(today()) end)
  map({ 'g' }, function() if load() then render() end end)
  map({ '<CR>' }, open_selected)
  map({ 'q', '<Esc>' }, close)
  local group = api.nvim_create_augroup('dgx-calendar', { clear = true })
  api.nvim_create_autocmd('VimResized', { group = group, callback = render })
  api.nvim_create_autocmd('WinResized', {
    group = group,
    callback = function()
      if vim.tbl_contains(vim.v.event.windows, fn.bufwinid(buf)) then render() end
    end,
  })
  api.nvim_create_autocmd('BufWipeout', {
    group = group, buffer = buf,
    callback = function()
      state = nil
      api.nvim_del_augroup_by_id(group)
    end,
  })
  return buf
end

--- <leader>ca: the calendar, at this month (after the once-a-month archive of
--- past calendar items). PICK: {prompt, f} to pick a day:
--- Return closes the calendar and calls f with the day.
function M.open(pick)
  local core = require('dgx').core_binary()
  if core then
    vim.system({ core, '--root', require('dgx').root, '--wait', '0', 'clear', 'monthly' }):wait()
  end
  local now = today()
  local y, m = decode(now)
  local from = api.nvim_get_current_buf()
  if not state then
    state = { buf = make_buffer() }
  end
  if from ~= state.buf then state.from = from end
  state.year, state.month, state.selected, state.pick = y, m, now, pick
  if not load() then return end
  api.nvim_set_current_buf(state.buf)
  local wo = vim.wo[0][0]
  wo.number, wo.relativenumber, wo.wrap, wo.list = false, false, false, false
  wo.signcolumn, wo.cursorline, wo.foldenable = 'no', false, false
  render()
end

--- "saturday 19 december 2026".
local function note_title(day)
  local y, m, d = decode(day)
  return (WEEKDAYS[weekday(day)] .. ' ' .. d .. ' ' .. MONTHS[m] .. ' ' .. y):lower()
end

--- <leader>to: pick a day, type the item; dgx-core adds it to calendar.dgx and
--- syncs it into the day's note.
function M.add()
  M.open({
    prompt = 'Add to calendar',
    f = function(day)
      vim.ui.input({ prompt = note_title(day) .. ': ' }, function(text)
        text = vim.trim(text or '')
        if text == '' then return vim.notify('Nothing to add') end
        local core = require('dgx').core_binary()
        if not core then
          return vim.notify('dgx: adding to the calendar needs dgx-core (run install.sh)',
                            vim.log.levels.WARN)
        end
        -- dgx-core waits for Syncthing first (up to 90 s)
        vim.system({ core, '--root', require('dgx').root, 'add', iso(day), text }, { text = true },
                   vim.schedule_wrap(function(result)
          if result.code == 0 then
            vim.notify(vim.trim(result.stdout or ''))
            vim.cmd('silent! checktime')
          elseif result.code == 3 then
            vim.notify("dgx: not added, Syncthing hasn't caught up", vim.log.levels.WARN)
          else
            vim.notify('dgx-core add: ' .. vim.trim(result.stderr or ''), vim.log.levels.WARN)
          end
        end))
      end)
    end,
  })
end

function M.setup()
  set_highlights()
  local group = api.nvim_create_augroup('dgx-calendar-setup', { clear = true })
  api.nvim_create_autocmd('ColorScheme', { group = group, callback = set_highlights })
  -- an open calendar redraws when calendar.dgx is saved
  api.nvim_create_autocmd('BufWritePost', {
    group = group, pattern = '*/planner/calendar.dgx',
    callback = function()
      if state and fn.bufwinid(state.buf) ~= -1 and load() then render() end
    end,
  })
  vim.keymap.set('n', '<leader>c', function() require('dgx.notes').prefix_hint('c') end,
                 { silent = true, desc = 'calendar: list the <leader>c keys' })
  vim.keymap.set('n', '<leader>ca', function() M.open() end, { silent = true, desc = 'dgx: the calendar (month grid)' })
  vim.keymap.set('n', '<leader>to', M.add, { silent = true, desc = 'dgx: add to the calendar' })
end

M._test = { day_number = day_number, decode = decode, grid_start = grid_start, fit = fit }

return M
