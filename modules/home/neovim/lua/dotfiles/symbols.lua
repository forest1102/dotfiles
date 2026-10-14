local util = require("dotfiles.util")

local M = {}

-- DocumentSymbol has `range`; flat SymbolInformation only has `location.range`.
local function range_of(symbol)
	return symbol.range or symbol.location.range
end

-- Structural kinds only; lua_ls and others also report locals and fields,
-- which would make every jump stop on a variable.
local kinds = {}
for _, name in ipairs({
	"Class",
	"Constructor",
	"Enum",
	"Function",
	"Interface",
	"Method",
	"Module",
	"Namespace",
	"Struct",
}) do
	kinds[vim.lsp.protocol.SymbolKind[name]] = true
end

local function line_of(symbol)
	return (symbol.selectionRange or range_of(symbol)).start.line
end

local function flatten(symbols, out)
	for _, symbol in ipairs(symbols) do
		if kinds[symbol.kind] then
			out[#out + 1] = symbol
		end
		flatten(symbol.children or {}, out)
	end
	return out
end

--- Find the next (direction 1) or previous (direction -1) structural symbol
--- relative to the cursor line, regardless of its depth in the symbol tree.
---@param symbols table[] textDocument/documentSymbol result
---@param pos { line: integer, character: integer } 0-based LSP position
---@param direction 1|-1
---@return table?
function M.adjacent(symbols, pos, direction)
	local list = flatten(symbols, {})
	table.sort(list, function(a, b)
		return line_of(a) < line_of(b)
	end)

	if direction > 0 then
		for _, symbol in ipairs(list) do
			if line_of(symbol) > pos.line then
				return symbol
			end
		end
	else
		for i = #list, 1, -1 do
			if line_of(list[i]) < pos.line then
				return list[i]
			end
		end
	end
end

---@param direction 1|-1
function M.jump(direction)
	local buf = vim.api.nvim_get_current_buf()
	local client = vim.lsp.get_clients({ bufnr = buf, method = "textDocument/documentSymbol" })[1]
	if not client then
		vim.notify("No LSP client provides document symbols", vim.log.levels.WARN)
		return
	end

	local win = vim.api.nvim_get_current_win()
	local params = { textDocument = vim.lsp.util.make_text_document_params(buf) }
	client:request("textDocument/documentSymbol", params, function(err, result)
		if err or not result or vim.api.nvim_get_current_win() ~= win then
			return
		end
		local cursor = vim.lsp.util.make_position_params(win, client.offset_encoding).position
		local target = M.adjacent(result, cursor, direction)
		if not target then
			return
		end
		local range = target.selectionRange or range_of(target)
		vim.cmd("normal! m'")
		vim.lsp.util.show_document(
			{ uri = params.textDocument.uri, range = range },
			client.offset_encoding,
			{ focus = true }
		)
	end, buf)
end

local function map_buffer(buf)
	-- Keep markdown's own ]] / [[ (jump across headings of any level).
	if vim.bo[buf].filetype == "markdown" then
		return
	end
	if #vim.lsp.get_clients({ bufnr = buf, method = "textDocument/documentSymbol" }) == 0 then
		return
	end

	util.map("n", "]]", function()
		M.jump(1)
	end, "Next symbol", { buffer = buf })
	util.map("n", "[[", function()
		M.jump(-1)
	end, "Previous symbol", { buffer = buf })
end

-- Buffer-local so it overrides ftplugin maps and leaves the built-in ]] / [[
-- in buffers without symbols. FileType re-runs ftplugins (e.g. on :edit), so
-- reapply after them.
vim.api.nvim_create_autocmd("LspAttach", {
	callback = function(event)
		map_buffer(event.buf)
	end,
})
vim.api.nvim_create_autocmd("FileType", {
	callback = function(event)
		vim.schedule(function()
			if vim.api.nvim_buf_is_valid(event.buf) then
				map_buffer(event.buf)
			end
		end)
	end,
})

return M
