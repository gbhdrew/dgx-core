-- Notes for .dgx in Neovim. Bound everywhere:
--   <leader>nf   find a note by title, or make one: type a new name (Return
--                with nothing matching, or Ctrl-n any time, takes what's typed)
--   <leader>ni   insert [[title]] for a note (or a new name) at the cursor
--   <leader>nb   backlinks: the lines in notes, day notes, scratch notes, the
--                calendar and rhythm that link to the current note (Return
--                jumps there, q closes)
--   <leader>np   open a saved web page (saved/), newest first
--   <leader>nl   save a web page's text to saved/
-- Pickers use fzf-lua when it and fzf are installed, else Neovim's own
-- prompt, where Tab completes fuzzily and Return takes what's typed.

local M = {}

local api, fn = vim.api, vim.fn
local uv = vim.uv or vim.loop
local dgx = require('dgx')

local function root_file(relative) return dgx.root .. '/' .. relative end

--- The real .dgx files in DIR: not hidden (.name, #name#), not Syncthing
--- conflict copies.
local function listed_files(dir)
  local files = {}
  for name, type in vim.fs.dir(dir) do
    if (type == 'file' or type == 'link') and name:match('%.dgx$')
        and not name:match('^[.#]') and not name:find('.sync-conflict-', 1, true) then
      local path = dir .. '/' .. name
      if uv.fs_stat(path) then table.insert(files, path) end
    end
  end
  table.sort(files)
  return files
end

local function first_line(path)
  local ok, lines = pcall(fn.readfile, path, '', 1)
  return ok and lines[1] or nil
end

--- The first line of the note at PATH, or its file name.
local function note_title(path)
  local title = first_line(path)
  if title and vim.trim(title) ~= '' then return vim.trim(title) end
  return fn.fnamemodify(path, ':t:r')
end

--- {title, path} of every note, by title.
local function all_notes()
  local notes = {}
  for _, path in ipairs(listed_files(root_file('notes'))) do
    table.insert(notes, { title = note_title(path), path = path })
  end
  table.sort(notes, function(a, b) return a.title:lower() < b.title:lower() end)
  return notes
end

-- ---------------------------------------------------------------------------
-- pickers: fzf-lua when it and fzf are installed, else Neovim's own prompt
-- with fuzzy Tab completion

local function have_fzf()
  return fn.executable('fzf') == 1 and pcall(require, 'fzf-lua')
end

local completion_items = {}

-- input()'s completion: the items matching what's typed, best first
function _G.__dgx_note_complete(arg_lead)
  if vim.trim(arg_lead) == '' then return completion_items end
  return fn.matchfuzzy(completion_items, arg_lead)
end

--- Asks for one of ITEMS (PROMPT), or with ANY, any text. ON_CHOICE gets
--- the choice, trimmed; ON_CANCEL (optional) is called instead when there's
--- none.
local function pick(prompt, items, any, on_choice, on_cancel)
  local chosen = false
  local function done(choice)
    choice = choice and vim.trim(choice) or ''
    if choice == '' then return end
    if not any and not vim.tbl_contains(items, choice) then
      vim.notify('No match: ' .. choice)
      return
    end
    chosen = true
    on_choice(choice)
  end
  if have_fzf() then
    local fzf_actions = {
      -- the best match; nothing matching: what's typed (with ANY)
      ['default'] = function(selected, opts)
        local first = selected and selected[1]
        done((first and first ~= '') and first or (any and opts.last_query or nil))
      end,
    }
    -- what's typed, even when it matches
    if any then fzf_actions['ctrl-n'] = function(_, opts) done(opts.last_query) end end
    require('fzf-lua').fzf_exec(items, {
      prompt = prompt .. '> ',
      winopts = {
        height = 0.5, width = 0.6, preview = { hidden = 'hidden' },
        -- the actions run after the window closes
        on_close = on_cancel and function()
          vim.defer_fn(function() if not chosen then on_cancel() end end, 50)
        end or nil,
      },
      actions = fzf_actions,
    })
  else
    completion_items = items
    local ok, choice = pcall(fn.input, {
      prompt = prompt .. ' (Tab completes): ',
      completion = 'customlist,v:lua.__dgx_note_complete',
      cancelreturn = '',
    })
    if ok then
      -- a partial name that matches just one item is that item
      if not any and not vim.tbl_contains(items, vim.trim(choice)) then
        local matches = fn.matchfuzzy(items, vim.trim(choice))
        if #matches == 1 then choice = matches[1] end
      end
      done(choice)
    end
    if not chosen and on_cancel then on_cancel() end
  end
end

--- Asks for a note: one of the notes' titles, or a new name. Calls
--- ON_NAME with the name.
local function prompt_for_note(prompt, on_name, on_cancel)
  pick(prompt, vim.tbl_map(function(note) return note.title end, all_notes()), true, on_name,
       on_cancel)
end

function M.find(on_cancel)
  prompt_for_note('Note', function(name)
    dgx.open_note(name)
    vim.cmd('stopinsert')
  end, on_cancel)
end

function M.insert_link()
  local win = api.nvim_get_current_win()
  local buf = api.nvim_get_current_buf()
  local row, col = unpack(api.nvim_win_get_cursor(win))
  prompt_for_note('Link to note', function(name)
    if not api.nvim_buf_is_valid(buf) then return end
    local line = api.nvim_buf_get_lines(buf, row - 1, row, false)[1] or ''
    -- before the character under the cursor
    local before = line:sub(col, col)
    local text = ((before ~= '' and not before:match('%s')) and ' ' or '') .. '[[' .. name .. ']]'
    api.nvim_buf_set_text(buf, row - 1, col, row - 1, col, { text })
    if api.nvim_win_is_valid(win) then
      api.nvim_set_current_win(win)
      api.nvim_win_set_cursor(win, { row, col + #text - 1 })
    end
  end)
end

-- ---------------------------------------------------------------------------
-- backlinks

local function file_lines(path)
  local ok, lines = pcall(fn.readfile, path)
  return ok and lines or {}
end

--- Files whose links count as backlinks.
local function link_files()
  local files = {}
  for _, dir in ipairs({ 'notes', 'planner/days', 'scratch' }) do
    if fn.isdirectory(root_file(dir)) == 1 then
      vim.list_extend(files, listed_files(root_file(dir)))
    end
  end
  for _, file in ipairs({ 'planner/calendar.dgx', 'planner/rhythm.dgx' }) do
    if uv.fs_stat(root_file(file)) then table.insert(files, root_file(file)) end
  end
  return files
end

local function in_note_dir(path)
  local dir = vim.fs.dirname(path)
  return dir == root_file('notes') or dir == root_file('saved')
end

--- A day note's date, a note's title, or the file name.
local function backlink_label(path)
  local day = path:match('/days/(%d%d%d%d%-%d%d%-%d%d)%.dgx$')
  if day then return day end
  if in_note_dir(path) then return note_title(path) end
  return vim.fs.basename(path)
end

function M.backlinks()
  local file = uv.fs_realpath(api.nvim_buf_get_name(0)) or ''
  if not in_note_dir(file) then
    vim.notify('Not a note (notes are in ' .. root_file('notes/') .. ')')
    return
  end
  local target = fn.fnamemodify(file, ':t:r')
  local rows, targets = { 'links to ' .. note_title(file), '' }, {}
  for _, path in ipairs(link_files()) do
    for number, line in ipairs(file_lines(path)) do
      for name in line:gmatch('%[%[([^%[%]]+)%]%]') do
        if dgx.slug(name) == target then
          table.insert(rows, backlink_label(path) .. ': ' .. vim.trim(line))
          targets[#rows] = { path, number }
          break
        end
      end
    end
  end
  if #rows == 2 then table.insert(rows, 'nothing links here yet') end

  local name = '*backlinks ' .. target .. '*'
  local buf = fn.bufnr(name)
  if buf == -1 then buf = api.nvim_create_buf(false, true) api.nvim_buf_set_name(buf, name) end
  vim.bo[buf].modifiable = true
  api.nvim_buf_set_lines(buf, 0, -1, false, rows)
  vim.bo[buf].modifiable = false
  vim.bo[buf].bufhidden = 'wipe'
  api.nvim_set_current_buf(buf)
  vim.wo.wrap = false
  api.nvim_win_set_cursor(0, { next(targets) and 3 or 1, 0 })
  local function visit()
    local t = targets[api.nvim_win_get_cursor(0)[1]]
    if not t then vim.notify('No link on this line') return end
    vim.cmd.edit(fn.fnameescape(t[1]))
    pcall(api.nvim_win_set_cursor, 0, { t[2], 0 })
    vim.cmd('normal! zv')
  end
  vim.keymap.set('n', '<CR>', visit, { buffer = buf, silent = true, desc = 'dgx: go to this link' })
  vim.keymap.set('n', 'q', function()
    local alt = fn.bufnr('#')
    if alt ~= -1 and alt ~= buf then api.nvim_set_current_buf(alt) else vim.cmd('bdelete') end
  end, { buffer = buf, silent = true, desc = 'dgx: close backlinks' })
end

-- ---------------------------------------------------------------------------
-- saved web pages

-- <leader>nl: a web page's text saved to
-- saved/ without opening it, by dgx-core save (src/web.rs). The address
-- starts as the URL under the cursor, else the one on the clipboard.

--- The http(s) URL under the cursor, else the first one on its line.
local function url_at_cursor()
  local line = api.nvim_get_current_line()
  local col = api.nvim_win_get_cursor(0)[2] + 1
  local found
  local init = 1
  while true do
    local s, e = line:find('https?://[^%s<>"\'%]%)]+', init)
    if not s then break end
    local url = line:sub(s, e):gsub('[.,;:!?]+$', '')
    local here = s <= col and col <= e
    if not found or here then found = url end
    if here then break end
    init = e + 1
  end
  return found
end

local function clipboard_url()
  local ok, text = pcall(fn.getreg, '+')
  text = ok and vim.trim(text or '') or ''
  return text:match('^https?://%S+$') and text or nil
end

function M.save_link()
  local core = require('dgx').core_binary()
  if not core then
    vim.notify('<leader>nl needs dgx-core: run install.sh', vim.log.levels.WARN)
    return
  end
  vim.ui.input({ prompt = 'Save the page at: ', default = url_at_cursor() or clipboard_url() or '' },
    function(url)
      url = url and vim.trim(url) or ''
      if url == '' then return end
      vim.notify('Fetching ' .. url .. '...')
      vim.system({ core, '--root', require('dgx').root, 'save', url }, { text = true },
        vim.schedule_wrap(function(result)
          if result.code == 0 then
            vim.notify(vim.trim(result.stdout) .. '  (<leader>np opens saved pages)')
          else
            vim.notify((vim.trim(result.stderr):gsub('^dgx%-core: ', '')), vim.log.levels.WARN)
          end
        end))
    end)
end

function M.saved_pages(on_cancel)
  local pages = {}
  if fn.isdirectory(root_file('saved')) == 1 then
    for _, path in ipairs(listed_files(root_file('saved'))) do
      local stat = uv.fs_stat(path)
      table.insert(pages, { title = note_title(path), path = path, time = stat and stat.mtime.sec or 0 })
    end
  end
  if #pages == 0 then
    vim.notify('No saved pages yet (<leader>nl saves one)')
    return
  end
  table.sort(pages, function(a, b) return a.time > b.time end)
  local by_title = {}
  for _, page in ipairs(pages) do by_title[page.title] = by_title[page.title] or page.path end
  local titles = vim.tbl_map(function(page) return page.title end, pages)
  local function open(title)
    if title and by_title[title] then vim.cmd.edit(fn.fnameescape(by_title[title])) end
  end
  pick('Saved page', titles, false, open, on_cancel)
end

-- ---------------------------------------------------------------------------
-- the dgx command (bin/dgx): nvim -c "lua require('dgx.notes').start('find')"

--- Runs the picker WHAT ('find' or 'saved') once Neovim is up; when nothing
--- is chosen and nothing else is open, quits, back to the shell.
function M.start(what)
  local function quit_if_empty()
    local buf = api.nvim_get_current_buf()
    if api.nvim_buf_get_name(buf) == '' and not vim.bo[buf].modified
        and #fn.getbufinfo({ buflisted = 1 }) <= 1 then
      vim.cmd('qall')
    end
  end
  local function run()
    if what == 'saved' then
      M.saved_pages(quit_if_empty)
    else
      M.find(quit_if_empty)
    end
  end
  if vim.v.vim_did_enter == 1 then run()
  else api.nvim_create_autocmd('VimEnter', { once = true, callback = run }) end
end

-- ---------------------------------------------------------------------------
-- key hints: <leader>n (or <leader>o in a dgx buffer) and a pause lists the keys
-- that can follow, then waits for one. Typed without
-- a pause the keys go straight to their mappings, and this never runs.
-- (Without it, a pause past 'timeoutlen' ran Space and then n: search.)

local ns_hint = api.nvim_create_namespace('dgx-hint')

local function leader()
  local l = vim.g.mapleader or '\\'
  return l == ' ' and '<Space>' or l
end

--- Lists the mappings starting with <leader>PREFIX (this buffer's first), waits
--- for a key, and runs the one it picks.
function M.prefix_hint(prefix)
  local full = leader() .. prefix
  local found, seen = {}, {}
  local maps = vim.list_extend(api.nvim_buf_get_keymap(0, 'n'), api.nvim_get_keymap('n'))
  for _, m in ipairs(maps) do
    local lhs = fn.keytrans(api.nvim_replace_termcodes(m.lhs, true, true, true))
    if #lhs > #full and lhs:sub(1, #full) == full then
      local rest = lhs:sub(#full + 1)
      if not seen[rest] then
        seen[rest] = true
        table.insert(found, { rest, (m.desc or m.rhs or ''):gsub('^dgx: ', '') })
      end
    end
  end
  table.sort(found, function(x, y) return x[1] < y[1] end)
  -- in a float at the bottom: a message in the command line could stop
  -- for "Press ENTER" when another one is showing
  local width = 0
  local lines = { '<leader>' .. prefix }
  for _, f in ipairs(found) do
    table.insert(lines, string.format(' %-3s %s', f[1], f[2]))
  end
  for _, l in ipairs(lines) do width = math.max(width, fn.strdisplaywidth(l)) end
  width = math.min(width + 1, vim.o.columns - 2)
  local hint_buf = api.nvim_create_buf(false, true)
  api.nvim_buf_set_lines(hint_buf, 0, -1, false, lines)
  api.nvim_buf_set_extmark(hint_buf, ns_hint, 0, 0, { end_col = #lines[1], hl_group = 'Title' })
  for i = 2, #lines do
    api.nvim_buf_set_extmark(hint_buf, ns_hint, i - 1, 1, { end_col = 4, hl_group = 'Special' })
  end
  local height = math.min(#lines, vim.o.lines - 4)
  local win = api.nvim_open_win(hint_buf, false, {
    relative = 'editor', style = 'minimal', border = 'rounded', focusable = false,
    row = vim.o.lines - vim.o.cmdheight - height - 3, col = 0,
    width = width, height = height, zindex = 250,
  })
  vim.cmd('redraw')
  local ok, key = pcall(fn.getcharstr)
  pcall(api.nvim_win_close, win, true)
  pcall(api.nvim_buf_delete, hint_buf, { force = true })
  vim.cmd('redraw')
  if not ok or key == '\27' then return end
  key = fn.keytrans(key)
  if not seen[key] then
    vim.notify('<leader>' .. prefix .. ' ' .. key .. ' is undefined')
    return
  end
  api.nvim_feedkeys(api.nvim_replace_termcodes(full .. key, true, false, true), 'm', false)
end

function M.setup()
  vim.keymap.set('n', '<leader>n', function() M.prefix_hint('n') end,
                 { silent = true, desc = 'notes: list the <leader>n keys' })
  local map = function(lhs, rhs, desc)
    vim.keymap.set('n', lhs, rhs, { silent = true, desc = desc })
  end
  map('<leader>nf', M.find, 'dgx: find / make a note')
  map('<leader>ni', M.insert_link, 'dgx: insert a [[note link]]')
  map('<leader>nb', M.backlinks, 'dgx: backlinks to this note')
  map('<leader>np', M.saved_pages, 'dgx: open a saved web page')
  map('<leader>nl', M.save_link, "dgx: save a web page's text (URL)")
end

return M
