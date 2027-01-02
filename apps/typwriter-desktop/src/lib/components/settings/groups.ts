// The settings sidebar's groups, in display order. Adding a setting means
// dropping it into one of the panes below; adding a *group* means writing the
// pane component and appending an entry here.

import type { Component } from "svelte";
import type { IconSvgElement } from "@hugeicons/svelte";
import {
  PaintBrush01Icon,
  FileCodeIcon,
  MagicWand01Icon,
  FloppyDiskIcon,
  GitCommitIcon,
  EyeIcon,
  TextFontIcon,
  TextCheckIcon,
  KeyboardIcon,
  CodeIcon,
  Settings01Icon,
  Layers01Icon,
} from "@hugeicons/core-free-icons";

import Appearance from "./groups/appearance.svelte";
import Editor from "./groups/editor.svelte";
import Formatting from "./groups/formatting.svelte";
import Saving from "./groups/saving.svelte";
import History from "./groups/history.svelte";
import Preview from "./groups/preview.svelte";
import Typst from "./groups/typst.svelte";
import Grammar from "./groups/grammar.svelte";
import Snippets from "./groups/snippets.svelte";
import Keymaps from "./groups/keymaps.svelte";
import General from "./groups/general.svelte";
import Accessibility from "./groups/accessibility.svelte";
import Extensions from "./groups/extensions.svelte";

export type SettingsGroupId =
  | "accessibility"
  | "appearance"
  | "editor"
  | "formatting"
  | "saving"
  | "history"
  | "preview"
  | "typst"
  | "grammar"
  | "snippets"
  | "keymaps"
  | "extensions"
  | "general";

export type SettingsSectionId = "app" | "editing" | "document";

export interface SettingsGroup {
  id: SettingsGroupId;
  label: string;
  section: SettingsSectionId;
  icon: IconSvgElement;
  component: Component;
}

export interface SettingsSection {
  id: SettingsSectionId;
  label?: string;
}

export const SETTINGS_SECTIONS: SettingsSection[] = [
  { id: "app" },
  { id: "editing", label: "Editing" },
  { id: "document", label: "Document" },
];

export const SETTINGS_GROUPS: SettingsGroup[] = [
  { id: "general", label: "General", section: "app", icon: Settings01Icon, component: General },
  {
    id: "appearance",
    label: "Appearance",
    section: "app",
    icon: PaintBrush01Icon,
    component: Appearance,
  },
  { id: "accessibility", label: "Accessibility", section: "app", icon: KeyboardIcon, component: Accessibility },
  { id: "editor", label: "Editor", section: "editing", icon: FileCodeIcon, component: Editor },
  {
    id: "formatting",
    label: "Formatting",
    section: "editing",
    icon: MagicWand01Icon,
    component: Formatting,
  },
  { id: "saving", label: "Saving", section: "editing", icon: FloppyDiskIcon, component: Saving },
  { id: "snippets", label: "Snippets", section: "editing", icon: CodeIcon, component: Snippets },
  { id: "keymaps", label: "Keymaps", section: "editing", icon: KeyboardIcon, component: Keymaps },
  { id: "extensions", label: "Extensions", section: "app", icon: Layers01Icon, component: Extensions },
  { id: "preview", label: "Preview", section: "document", icon: EyeIcon, component: Preview },
  { id: "typst", label: "Typst", section: "document", icon: TextFontIcon, component: Typst },
  { id: "grammar", label: "Grammar", section: "document", icon: TextCheckIcon, component: Grammar },
  { id: "history", label: "History", section: "document", icon: GitCommitIcon, component: History },
];

export const DEFAULT_SETTINGS_GROUP: SettingsGroupId = "appearance";
