import { calendarApi } from "./api/calendar.ts";
import { candidatesApi } from "./api/candidates.ts";
import { clientsApi } from "./api/clients.ts";
import { jobsApi } from "./api/jobs.ts";
import { resumesApi } from "./api/resumes.ts";
import { syncApi } from "./api/sync.ts";
import { updaterApi } from "./api/updater.ts";

export { isTauri } from "./api/client.ts";
export * from "./api/sync.ts";
export * from "./api/types.ts";

export const api = {
  ...clientsApi,
  ...jobsApi,
  ...candidatesApi,
  ...resumesApi,
  ...calendarApi,
  ...syncApi,
  ...updaterApi,
};
