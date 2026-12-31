// kaeru install wrote this file, and kaeru uninstall deletes it. It runs
// "kaeru hook oh-my-pi" when a session starts or changes in Oh My Pi's
// terminal interface, so that kaeru knows which session runs in which
// terminal tab.
import { spawn } from "node:child_process";

export default function (pi) {
	// What this session told kaeru last. Oh My Pi calls this function again
	// for each subagent, so each one has its own.
	let told = "";
	const tell = (ctx) => {
		try {
			// Subagents run in the process of the session that they work for.
			const main = !ctx.agent || ctx.agent.kind === "main";
			const sessions = ctx.sessionManager;
			const file = sessions.getSessionFile();
			// A session that Oh My Pi doesn't save can't be resumed.
			if (ctx.mode !== "tui" || !main || !file) return;
			const input = JSON.stringify({
				session_id: sessions.getSessionId(),
				cwd: sessions.getCwd(),
				transcript_path: file,
			});
			if (input === told) return;
			told = input;
			const kaeru = spawn("kaeru", ["hook", "oh-my-pi"], {
				stdio: ["pipe", "ignore", "ignore"],
				windowsHide: true,
			});
			// An error with no listener would end the session, for example
			// when kaeru isn't on the PATH.
			kaeru.on("error", () => {});
			kaeru.stdin.on("error", () => {});
			kaeru.stdin.end(input);
			kaeru.unref();
		} catch {
			// Nothing here may stop Oh My Pi.
		}
	};
	pi.on("session_start", (_event, ctx) => tell(ctx));
	pi.on("session_switch", (_event, ctx) => tell(ctx));
	pi.on("session_branch", (_event, ctx) => tell(ctx));
	// Moving a session to another folder or file changes it with no event of
	// its own, so kaeru learns about it once the agent answers.
	pi.on("agent_end", (_event, ctx) => tell(ctx));
}
