-- Saving notes on their own: files under the notes folder ($DGX_ROOT) are
-- saved 2 seconds after you stop typing, so there are no unsaved notes left
-- behind when you jump to another one. Quitting saves them too.
--
-- Not saved:
-- - the buffer you're typing in, while in insert mode
-- - a file that changed on disk since it was read (:e takes the file's, :w!
--   keeps yours)
-- - while Syncthing hasn't caught up (dgx-core syncthing), so an old copy
--   isn't written over
--
-- Off with vim.g.dgx_autosave = false.

local M = {}
local api, fn, uv = vim.api, vim.fn, vim.uv

M.idle_ms = 2000

local function notes_folder()
  local root = require('dgx').root
  return uv.fs_realpath(root) or root
end

local function stat_key(path)
  local st = uv.fs_stat(path)
  return st and (st.mtime.sec .. '.' .. st.mtime.nsec .. ':' .. st.size) or nil
end

--- Remembers the file's state on disk as the buffer last saw it.
local function remember(buf)
  local name = api.nvim_buf_get_name(buf)
  if name ~= '' then vim.b[buf].dgx_disk = stat_key(name) end
end

local function note_file(buf)
  if not api.nvim_buf_is_loaded(buf) or vim.bo[buf].buftype ~= '' or vim.bo[buf].readonly then
    return false
  end
  local name = api.nvim_buf_get_name(buf)
  if name == '' then return false end
  local real = uv.fs_realpath(vim.fs.dirname(name))
  local folder = notes_folder()
  return real ~= nil and (real == folder or real:sub(1, #folder + 1) == folder .. '/')
end

--- The modified notes that may be saved now.
local function candidates(quitting)
  local out = {}
  local insert = fn.mode():sub(1, 1) == 'i'
  for _, buf in ipairs(api.nvim_list_bufs()) do
    if vim.bo[buf].modified and note_file(buf)
        and not (insert and not quitting and buf == api.nvim_get_current_buf()) then
      local name = api.nvim_buf_get_name(buf)
      local now = stat_key(name)
      -- a file that's gone is saved (made again); one changed since read isn't
      if now == nil or vim.b[buf].dgx_disk == nil or now == vim.b[buf].dgx_disk then
        table.insert(out, buf)
      elseif not vim.b[buf].dgx_told then
        vim.b[buf].dgx_told = true
        vim.notify(fn.fnamemodify(name, ':t') .. ' changed on disk, so it isn\'t saved on its own'
                   .. ' (:e takes the file\'s, :w! keeps yours)', vim.log.levels.WARN)
      end
    end
  end
  return out
end

local function save(bufs)
  for _, buf in ipairs(bufs) do
    if api.nvim_buf_is_valid(buf) and vim.bo[buf].modified then
      api.nvim_buf_call(buf, function() pcall(vim.cmd, 'silent update') end)
    end
  end
end

--- Saves what can be saved, once Syncthing has caught up (one look, no
--- waiting). SYNC: decide now (quitting) instead of in the background.
function M.save_now(sync, quitting)
  local bufs = candidates(quitting)
  if #bufs == 0 then return end
  local core = require('dgx').core_binary()
  if not core then return save(bufs) end
  local args = { core, '--root', require('dgx').root, 'syncthing' }
  if sync then
    local code = vim.system(args):wait().code
    if code == 3 then
      vim.notify("Not saved: Syncthing hasn't caught up (dgx-core syncthing)", vim.log.levels.WARN)
      return
    end
    return save(bufs)
  end
  vim.system(args, {}, vim.schedule_wrap(function(result)
    if result.code == 3 then
      M.schedule(5000) -- try again
    else
      save(candidates(false))
    end
  end))
end

local timer
--- Saves after MS (default idle_ms) without typing.
function M.schedule(ms)
  if not timer then timer = uv.new_timer() end
  timer:stop()
  timer:start(ms or M.idle_ms, 0, vim.schedule_wrap(function()
    -- not mid-command (a prompt, a picker) or mid-insert
    local mode = fn.mode()
    if mode:sub(1, 1) == 'c' or fn.getcmdwintype() ~= '' then
      return M.schedule()
    end
    M.save_now(false, false)
  end))
end

function M.setup()
  if vim.g.dgx_autosave == false then return end
  local group = api.nvim_create_augroup('dgx-autosave', { clear = true })
  api.nvim_create_autocmd({ 'BufReadPost', 'BufWritePost', 'FileChangedShellPost' }, {
    group = group,
    callback = function(args)
      remember(args.buf)
      vim.b[args.buf].dgx_told = nil
    end,
  })
  api.nvim_create_autocmd({ 'TextChanged', 'TextChangedI', 'InsertLeave' }, {
    group = group,
    callback = function(args)
      if vim.bo[args.buf].modified and note_file(args.buf) then M.schedule() end
    end,
  })
  -- leaving: save now (a jump to another note, then :q)
  api.nvim_create_autocmd('QuitPre', {
    group = group,
    callback = function() M.save_now(true, true) end,
  })
  -- buffers already open when this was set up
  for _, buf in ipairs(api.nvim_list_bufs()) do
    if api.nvim_buf_is_loaded(buf) then remember(buf) end
  end
end

return M
