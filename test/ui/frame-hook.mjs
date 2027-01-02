// Resolves "@i3cm/ui" to the frame's implementation for component tests. The frame's ui/
// directory comes from the environment variable I3CM_FRAME_UI (e.g. the kernel's ui/).
import { register } from "node:module";

if (process.env.I3CM_FRAME_UI) register("./frame-resolve.mjs", import.meta.url, { data: { ui: process.env.I3CM_FRAME_UI } });
