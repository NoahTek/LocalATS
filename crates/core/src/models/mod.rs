pub mod calendar;
pub mod candidate;
pub mod client;
pub mod job;
pub mod pipeline;
pub mod sync;

pub use calendar::{
    CalendarEventFilter, CalendarEventItem, CalendarEventStatus, CalendarEventType, EventNote,
    NewCalendarEvent, UpdateCalendarEvent,
};

pub use candidate::{
    CandidateBoardCard, CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateResume,
    CandidateSource, JobApplication, NewCandidateProfile, NewJobApplication, SubmissionDetail,
    TagRecord, UpdateCandidateProfile,
};
pub use client::{Client, ClientNote, NewClient, UpdateClient};
pub use job::{EmploymentType, Job, JobAttachment, JobNote, JobStatus, NewJob, UpdateJob};
pub use pipeline::{
    PipelineStage, PipelineStageTemplate, StageDeleteMigration, StageType, UpdateJobPipeline,
    UpdatePipelineStageInput,
};
pub use sync::{
    SyncApplyPullResult, SyncChange, SyncConflict, SyncPullResponse, SyncPushRequest,
    SyncPushResult, SyncStatusInfo, SyncTable,
};
