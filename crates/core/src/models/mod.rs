pub mod calendar;
pub mod client;
pub mod job;
pub mod pipeline;
pub mod candidate;
pub mod sync;

pub use calendar::{
    CalendarEventFilter, CalendarEventItem, CalendarEventStatus, CalendarEventType, EventNote,
    NewCalendarEvent, UpdateCalendarEvent,
};

pub use client::{Client, ClientNote, NewClient, UpdateClient};
pub use job::{Job, JobAttachment, JobNote, NewJob, UpdateJob, EmploymentType, JobStatus};
pub use pipeline::{
    PipelineStage, PipelineStageTemplate, StageDeleteMigration, StageType, UpdateJobPipeline,
    UpdatePipelineStageInput,
};
pub use candidate::{
    CandidateProfile, NewCandidateProfile, UpdateCandidateProfile,
    JobApplication, NewJobApplication,
    CandidateResume, CandidateNote,
    SubmissionDetail, CandidateBoardCard, CandidatePoolEntry,
    CandidateSource, TagRecord,
};
pub use sync::{
    SyncApplyPullResult, SyncChange, SyncConflict, SyncPullResponse, SyncPushRequest,
    SyncPushResult, SyncStatusInfo, SyncTable,
};
