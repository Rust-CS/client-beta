// RustClient UI test plugin: draws HUD / DHUD / menu / chat samples for screenshot comparison.
// Needs AMXX 1.8.3+ (dhud, client_print_color). Compile with amxxpc, load in plugins.ini.
//
// Say or console:
//   /uitest   everything at once (staggered, 12 s)    /hudtest   HudText effects 0/1/2 + positions
//   /dhudtest DHUD samples                            /menutest  menu with \w \r \y \d \R
//   /chattest chat colors (\x01 \x03 \x04)            /uiclear   clear HUD channels and menu
//   /motdtest MOTD page talking to the game (same page as tools/motd/bridge.html)

#include <amxmodx>

#define PLUGIN  "RustClient UI Test"
#define VERSION "1.0"

public plugin_init()
{
	register_plugin(PLUGIN, VERSION, "RustClient")

	register_clcmd("say /uitest",   "cmd_all")
	register_clcmd("uitest",        "cmd_all")
	register_clcmd("say /hudtest",  "cmd_hud")
	register_clcmd("hudtest",       "cmd_hud")
	register_clcmd("say /dhudtest", "cmd_dhud")
	register_clcmd("dhudtest",      "cmd_dhud")
	register_clcmd("say /menutest", "cmd_menu")
	register_clcmd("menutest",      "cmd_menu")
	register_clcmd("say /chattest", "cmd_chat")
	register_clcmd("chattest",      "cmd_chat")
	register_clcmd("say /motdtest", "cmd_motd")
	register_clcmd("motdtest",      "cmd_motd")
	register_clcmd("say /uiclear",  "cmd_clear")
	register_clcmd("uiclear",       "cmd_clear")

	register_menucmd(register_menuid("RC UI Test"), 1023, "menu_handler")
}

public cmd_all(id)
{
	cmd_hud(id)
	cmd_dhud(id)
	cmd_menu(id)
	cmd_chat(id)
	return PLUGIN_HANDLED
}

public cmd_hud(id)
{
	// channel, x, y, effect, fxtime, hold, fadein, fadeout, colors: see set_hudmessage(r,g,b,x,y,effects,fxtime,holdtime,fadein,fadeout,channel)

	// effect 0: fade in 1.5s, hold 6s, fade out 1.5s - top left
	set_hudmessage(255, 160, 0, 0.02, 0.02, 0, 0.0, 6.0, 1.5, 1.5, 1)
	show_hudmessage(id, "HUD effect 0: fade (top-left)^nsecond line, x=0.02 y=0.02")

	// centered horizontally (x=-1), upper third
	set_hudmessage(0, 255, 0, -1.0, 0.25, 0, 0.0, 6.0, 0.5, 0.5, 2)
	show_hudmessage(id, "HUD centered x=-1 y=0.25^nRussian: Привет, мир! Звание: Бог сервера")

	// effect 1: flicker, second color (highlight) in red
	set_hudmessage(80, 160, 255, -1.0, 0.40, 1, 0.0, 6.0, 0.5, 1.0, 3)
	show_hudmessage(id, "HUD effect 1: flicker")

	// effect 2: write out, 0.05 s per char, 0.5 s cool-down
	set_hudmessage(255, 255, 255, -1.0, 0.50, 2, 0.5, 6.0, 0.05, 1.5, 4)
	show_hudmessage(id, "HUD effect 2: typewriter, one char per 0.05 s")

	// right aligned (negative x), bottom aligned (negative y)
	set_hudmessage(255, 80, 80, -0.02, -0.15, 0, 0.0, 6.0, 0.5, 0.5, -1)
	show_hudmessage(id, "HUD right/bottom aligned^nx=-0.02 y=-0.15")

	return PLUGIN_HANDLED
}

public cmd_dhud(id)
{
	// show_dhudmessage uses svc_director
	set_dhudmessage(255, 255, 255, -1.0, 0.60, 0, 0.0, 6.0, 1.0, 1.0)
	show_dhudmessage(id, "DHUD white, centered, fade 1 s")

	set_dhudmessage(255, 160, 0, 0.02, 0.35, 0, 0.0, 6.0, 0.5, 0.5)
	show_dhudmessage(id, "DHUD amber at x=0.02 y=0.35")

	set_dhudmessage(0, 200, 255, -1.0, 0.70, 2, 0.5, 6.0, 0.04, 1.0)
	show_dhudmessage(id, "DHUD effect 2: typewriter")

	return PLUGIN_HANDLED
}

public cmd_menu(id)
{
	new text[512]
	formatex(text, charsmax(text), "\yRC UI Test \d| \wMenu colors^n\dgrey line (\d)^n^n\r1. \wwhite item \y[yellow]^n\r2. \rred item \y[on]^n\r3. \dDisabled item \y[off]^n\r4. \wRight\R\yaligned^n^n\r0. \wExit")
	show_menu(id, 1023, text, 20, "RC UI Test")
	return PLUGIN_HANDLED
}

public menu_handler(id, key)
{
	client_print(id, print_chat, "[RC UI Test] menu key %d", key + 1)
	return PLUGIN_HANDLED
}

public cmd_chat(id)
{
	// \x01 default (yellow), \x03 team color, \x04 green
	client_print_color(id, print_team_default, "^4[RC] ^1default ^3team color ^4green ^1default again")
	client_print_color(id, print_team_red,     "^4[RC] ^3Terrorist color ^1and ^4green")
	client_print_color(id, print_team_blue,    "^4[RC] ^3CT color ^1and ^4green")
	client_print_color(id, print_team_grey,    "^4[RC] ^3spectator/grey color ^1and ^4green")
	client_print(id, print_chat, "print_chat plain text: Привет, мир!")
	client_print(id, print_center, "print_center sample")
	return PLUGIN_HANDLED
}

public cmd_motd(id)
{
	show_motd(id, "<!DOCTYPE html><meta charset=^"utf-8^"><style>body{margin:0;padding:24px;background:#111;color:#ffb000;font:20px sans-serif}input,button{font:inherit;color:inherit;background:#222;border:1px solid #ffb000;padding:8px 14px;margin:4px 0}button:hover{background:#4a3500;cursor:pointer}</style><h2 id=^"i^"></h2><form id=^"f^"><input id=^"t^" placeholder=^"Сообщение^" autofocus> <button>Сказать в чат</button></form><button onclick=^"rustclient.command('jointeam 1')^">За террористов</button><button onclick=^"rustclient.command('jointeam 2')^">За спецназ</button><button onclick=^"rustclient.close()^">Закрыть</button><script>const r = window.rustclient;i.textContent = r ? r.info.server + ' · ' + r.info.map : 'Нужен RustClient';f.onsubmit = e => { e.preventDefault(); if (t.value) r.command('say ' + t.value); t.value = ''; };</script>", "RC MOTD Test")
	return PLUGIN_HANDLED
}

public cmd_clear(id)
{
	for (new channel = 1; channel <= 4; channel++)
	{
		set_hudmessage(0, 0, 0, 0.0, 0.0, 0, 0.0, 0.1, 0.0, 0.0, channel)
		show_hudmessage(id, " ")
	}
	show_menu(id, 0, "", 1)
	return PLUGIN_HANDLED
}
