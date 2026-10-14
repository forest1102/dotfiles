local function run()
	local root = vim.fn.getcwd()
	package.path = root .. "/modules/home/neovim/lua/?.lua;" .. package.path
	package.loaded["dotfiles.util"] = { map = function() end }
	local symbols = require("dotfiles.symbols")
	local kind = vim.lsp.protocol.SymbolKind

	local function sym(name, from, to, symbol_kind, children)
		-- LSP range ends are exclusive; end past column 0 so `to` is inside.
		local range = { start = { line = from, character = 0 }, ["end"] = { line = to, character = 1 } }
		return {
			name = name,
			kind = symbol_kind or kind.Function,
			range = range,
			selectionRange = range,
			children = children,
		}
	end

	local function name_of(result)
		return result and result.name or nil
	end

	local function eq(actual, expected, label)
		assert(actual == expected, label .. ": expected " .. vim.inspect(expected) .. ", got " .. vim.inspect(actual))
	end

	-- A(0-9){ a1(1-3){ local x(2) }, a2(4-6) }, B(10-20){ b1(11-12) }, C(21-30)
	-- B is listed before A to check that symbols are ordered by position.
	local tree = {
		sym("B", 10, 20, kind.Class, { sym("b1", 11, 12, kind.Method) }),
		sym("A", 0, 9, kind.Class, {
			sym("a1", 1, 3, kind.Method, { sym("x", 2, 2, kind.Variable) }),
			sym("a2", 4, 6, kind.Method),
		}),
		sym("C", 21, 30),
	}
	local function at(line)
		return { line = line, character = 0 }
	end

	eq(name_of(symbols.adjacent(tree, at(0), 1)), "a1", "next descends into children")
	eq(name_of(symbols.adjacent(tree, at(1), 1)), "a2", "variables are skipped")
	eq(name_of(symbols.adjacent(tree, at(4), 1)), "B", "next climbs out to parent level")
	eq(name_of(symbols.adjacent(tree, at(5), 1)), "B", "next from inside a body")
	eq(name_of(symbols.adjacent(tree, at(10), -1)), "a2", "prev crosses into previous subtree")
	eq(name_of(symbols.adjacent(tree, at(15), -1)), "b1", "prev from inside a body")
	eq(symbols.adjacent(tree, at(21), 1), nil, "no next after last symbol")
	eq(symbols.adjacent(tree, at(0), -1), nil, "no prev before first symbol")

	-- flat SymbolInformation results use location.range
	local flat = {
		{ name = "f", kind = kind.Function, location = { range = sym("", 0, 1).range } },
		{ name = "g", kind = kind.Function, location = { range = sym("", 3, 4).range } },
	}
	eq(name_of(symbols.adjacent(flat, at(0), 1)), "g", "flat next")
end

local ok, error = xpcall(run, debug.traceback)
if not ok then
	vim.api.nvim_err_writeln(error)
	vim.cmd("cquit 1")
end
vim.cmd("qa!")
