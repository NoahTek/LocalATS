pub mod client;
pub mod job;
pub mod pipeline;
pub mod candidate;

pub use client::{Client, ClientNote, NewClient, UpdateClient};
pub use job::{Job, JobNote, NewJob, UpdateJob, EmploymentType, JobStatus};
pub use pipeline::{PipelineStage, NewPipelineStage, StageType};
pub use candidate::{
    CandidateProfile, NewCandidateProfile, UpdateCandidateProfile,
    JobApplication, NewJobApplication,
    CandidateResume, CandidateNote,
    SubmissionDetail, CandidateBoardCard, CandidatePoolEntry,
};
