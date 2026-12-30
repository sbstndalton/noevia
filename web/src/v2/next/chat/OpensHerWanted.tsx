// "What opens her" is a page of its own in the new front end (next/menu/opens). What leads to it from the talk, the notices, is today's and asks for today's window; this takes him to the page.
import type { NovieTab } from '../../data/novie-tab';
import { goPath } from '../../shell/routes';
import { useOpensHerWanted } from '../menu/opens/OpensHer';

const there = () => goPath('agents', 'more', 'opens');
/** Drawn only with the new front end: on today's page the window opens. */
export function OpensHerWanted({ tab }: { tab: NovieTab }) { useOpensHerWanted(tab, there); return null; }
