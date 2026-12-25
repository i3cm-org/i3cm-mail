import type { ProfileDef } from "@i3cm/lib";

/**
 * The way module of the fetching drone. It is empty for now: the drone stores mails with
 * `mail:import` and gets the profile `mail:fetcher` (or `mail:importer`). The module exists so that
 * an operator activates the way explicitly.
 */
export const module = { name: "mail-imap", requires: ["base", "dms", "mail"], version: "0.16.2-alpha.1" };
export const rooms: string[] = [];
export const profiles: ProfileDef[] = [];
