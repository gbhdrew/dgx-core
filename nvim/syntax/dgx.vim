" .dgx files: the highlighting that
" goes by pattern. Bullets, [todo] / [wip] / [done], time budgets, section
" totals and existing paths are drawn by lua/dgx/init.lua, as they depend on
" the line they're on or on the disk. Colors: lua/dgx/init.lua.

if exists('b:current_syntax')
  finish
endif

" http(s) / file URL, not ending in trailing sentence punctuation
syntax match dgxUrl /\v<(https?|file):\/\/[^ \t<>"']*[^ \t<>"'.,;:!?)\]]/

" days of the week, any case
syntax match dgxWeekday /\c\v<(monday|tuesday|wednesday|thursday|friday|saturday|sunday)>/

" @oct 14 / @oct 14 15:00 / @2026-10-14 / due:oct 20
syntax match dgxDate /\c\v(\w|\@)@<!(\@|due:)(\d{4}-\d{1,2}-\d{1,2}|\a{3,9} \d{1,2})( \d{1,2}:\d{2})?>/

" [[note name]]: a link to a note (Return opens it)
syntax match dgxNoteLink /\v\[\[[^\[\]]+\]\]/

" [~/some/dir]: a path in single brackets (Return opens a terminal there)
syntax match dgxTermLink /\v(\[)@<!\[(\~|\.{1,2})?\/[^\[\]]*\](\])@!/

" " ~k3f9" at the end of a line: the id linking a calendar item and its copy
syntax match dgxSyncId /\v\s\zs\~[0-9a-z]{4}\ze\s*$/

let b:current_syntax = 'dgx'
