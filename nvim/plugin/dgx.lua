-- Turns the .dgx support on when Neovim starts.
if vim.g.loaded_dgx then return end
vim.g.loaded_dgx = true
require('dgx').setup()
