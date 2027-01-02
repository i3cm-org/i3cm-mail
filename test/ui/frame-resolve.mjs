import path from "node:path";
import { pathToFileURL } from "node:url";

let ui = null;
export function initialize(data) { ui = data.ui; }
export async function resolve(specifier, context, next) {
  if (specifier === "@i3cm/ui") return { url: pathToFileURL(path.join(ui, "lib", "i3cm-ui.js")).href, shortCircuit: true };
  return next(specifier, context);
}
