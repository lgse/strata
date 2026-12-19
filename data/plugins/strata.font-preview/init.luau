--!strict

local sfnt = require("./sfnt")
local specimen = require("./specimen")

local M = {}

-- Fills the %{name} placeholders of a translated message.
local function fill(message: string, values: { [string]: string | number }): string
	local filled = string.gsub(message, "%%{([%w_]+)}", function(name: string): string
		local value = values[name]
		return if type(value) == "number" then string.format("%d", value) else (value or "%{" .. name .. "}")
	end)
	return filled
end

local function cfg_string(cfg: JsonObject, key: string, default: string): string
	local v = cfg[key]
	if type(v) == "string" and #v > 0 then
		return v
	end
	return default
end

local function cfg_number(cfg: JsonObject, key: string, default: number): number
	local v = cfg[key]
	if type(v) == "number" then
		return v
	end
	return default
end

local function cfg_bool(cfg: JsonObject, key: string, default: boolean): boolean
	local v = cfg[key]
	if type(v) == "boolean" then
		return v
	end
	return default
end

function M.preview(ctx: PreviewCtx): SimplePreview?
	local meta = sfnt.parse()
	if not meta then
		return nil
	end

	local sample_text = cfg_string(ctx.config, "sample_text", "The quick brown fox jumps over the lazy dog")
	local font_size = cfg_number(ctx.config, "font_size", 28)
	local show_metrics = cfg_bool(ctx.config, "show_metrics", true)
	local render_mode = cfg_string(ctx.config, "render_mode", "auto")

	local display_family = meta.family or ctx.file.stem
	local badges: { PreviewBadge } = {
		{ label = meta.format, tone = "accent" },
	}
	if meta.flavor then
		table.insert(badges, { label = meta.flavor, tone = "muted" })
	end
	if meta.subfamily then
		table.insert(badges, { label = meta.subfamily, tone = "default" })
	end

	local header_details: { string } = { meta.format }
	if meta.num_glyphs then
		table.insert(header_details, fill(strata.i18n.tr("%{count} glyphs"), { count = meta.num_glyphs }))
	else
		table.insert(header_details, fill(strata.i18n.tr("%{count} tables"), { count = meta.num_tables }))
	end
	if meta.units_per_em then
		table.insert(header_details, string.format("%d UPM", meta.units_per_em))
	end

	local info: { InfoEntry } = {
		{ label = strata.i18n.tr("FAMILY"), value = display_family, copyable = true },
	}
	if meta.subfamily then
		table.insert(info, { label = strata.i18n.tr("STYLE"), value = meta.subfamily })
	end
	if meta.full_name and meta.full_name ~= display_family then
		table.insert(info, { label = strata.i18n.tr("FULL NAME"), value = meta.full_name })
	end
	if meta.version then
		table.insert(info, { label = strata.i18n.tr("VERSION"), value = meta.version, monospace = true })
	end
	table.insert(info, {
		label = strata.i18n.tr("FORMAT"),
		value = if meta.flavor then meta.format .. " (" .. meta.flavor .. ")" else meta.format,
	})
	table.insert(info, {
		label = strata.i18n.tr("TABLES"),
		value = tostring(meta.num_tables),
		monospace = true,
	})

	if show_metrics then
		if meta.num_glyphs then
			table.insert(info, {
				label = strata.i18n.tr("GLYPHS"),
				value = tostring(meta.num_glyphs),
				monospace = true,
			})
		end
		if meta.units_per_em then
			table.insert(info, {
				label = strata.i18n.tr("UNITS / EM"),
				value = tostring(meta.units_per_em),
				monospace = true,
			})
		end
		if meta.ascender and meta.descender then
			local gap = meta.line_gap or 0
			table.insert(info, {
				label = strata.i18n.tr("METRICS"),
				value = fill(strata.i18n.tr("Asc %{ascender} · Desc %{descender} · Gap %{gap}"), {
					ascender = meta.ascender,
					descender = meta.descender,
					gap = gap,
				}),
				monospace = true,
			})
		end
		if meta.bbox then
			table.insert(info, { label = strata.i18n.tr("BOUNDING BOX"), value = meta.bbox, monospace = true })
		end
		if meta.total_sfnt_size then
			table.insert(info, {
				label = strata.i18n.tr("UNCOMPRESSED SFNT"),
				value = string.format("%d B", meta.total_sfnt_size),
				monospace = true,
			})
		end
	end

	if meta.license then
		table.insert(info, {
			label = strata.i18n.tr("LICENSE"),
			value = specimen.truncate_utf8(meta.license, 140, "…"),
		})
	end

	local notices: { string } = {}
	if meta.compressed_tables and not meta.family then
		table.insert(notices, strata.i18n.tr("Webfont tables are compressed; showing container header metadata."))
	end

	local image: SimpleImage? = nil
	if render_mode ~= "metadata_only" then
		local is_sfnt = meta.format == "TrueType" or meta.format == "OpenType CFF" or meta.format == "TrueType Collection"
		local rendered_png: buffer? = nil
		if is_sfnt then
			rendered_png = specimen.try_render_magick(ctx.file.path, sample_text, font_size, ctx.viewport.is_light)
		end

		if rendered_png then
			image = {
				png_bytes = rendered_png,
				fit = "contain",
				zoomable = true,
				caption = string.format("%s · %d pt", display_family, math.floor(font_size)),
			}
		else
			local rgba = specimen.render_fallback_rgba(
				display_family,
				sample_text,
				meta.ascender,
				meta.descender,
				meta.units_per_em,
				ctx.viewport.is_light
			)
			image = {
				rgba = rgba,
				fit = "contain",
				zoomable = true,
				caption = display_family .. " · " .. strata.i18n.tr("Metric specimen"),
			}
		end
	end

	return ui.simple_preview({
		image = image,
		header_details = header_details,
		badges = badges,
		info = info,
		notices = notices,
	})
end

return M
