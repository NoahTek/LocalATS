import { calendarApi } from "./api/calendar";
import { candidatesApi } from "./api/candidates";
import { clientsApi } from "./api/clients";
import { jobsApi } from "./api/jobs";
import { resumesApi } from "./api/resumes";
import { updaterApi } from "./api/updater";

export { isTauri } from "./api/client";
export * from "./api/types";

export const api = {
  ...clientsApi,
  ...jobsApi,
  ...candidatesApi,
  ...resumesApi,
  ...calendarApi,
  ...updaterApi,
};
