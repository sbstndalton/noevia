import type { Project } from "../../shared/types";
import type { ChatModelChoice } from "./chat-model-choice";

/** The one model that will answer this chat, or null when it is not one named model: the chat's own choice wins (true Auto is no named model), else the
 *  project's manual model; a chat that follows the account's routing default, or an Automatic choice, has none. */
export function activeModelName(choice: ChatModelChoice | null, project: Pick<Project, "routing" | "model"> | null): string | null {
  if (choice) return choice.routing === "manual" ? choice.model : null;
  return project && project.routing === "manual" && project.model ? project.model : null;
}
