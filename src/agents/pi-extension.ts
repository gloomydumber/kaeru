// kaeru install wrote this file, and kaeru uninstall deletes it. It runs
// "kaeru hook pi" when a session starts in pi's terminal interface, so that
// kaeru knows which session runs in which terminal tab.
import { spawn } from "node:child_process";

export default function (pi) {
	pi.on("session_start", (_event, ctx) => {
		try {
			// pi before 0.78.1 has no ctx.mode, only ctx.hasUI.
			const tui = ctx.mode === undefined ? ctx.hasUI : ctx.mode === "tui";
			const sessions = ctx.sessionManager;
			const file = sessions.getSessionFile();
			// A session that pi doesn't save can't be resumed.
			if (!tui || !file) return;
			const kaeru = spawn("kaeru", ["hook", "pi"], {
				stdio: ["pipe", "ignore", "ignore"],
				windowsHide: true,
			});
			// An error with no listener would stop pi, for example when kaeru
			// isn't on the PATH.
			kaeru.on("error", () => {});
			kaeru.stdin.on("error", () => {});
			kaeru.stdin.end(
				JSON.stringify({
					session_id: sessions.getSessionId(),
					cwd: sessions.getCwd(),
					transcript_path: file,
				}),
			);
			kaeru.unref();
		} catch {
			// Nothing here may stop pi.
		}
	});
}
