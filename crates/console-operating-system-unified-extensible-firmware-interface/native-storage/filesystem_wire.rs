//! One filesystem attempt per process. RDI identifies its volume endpoint.
//! RAX is the command and RSI is the relative sector (zero for every other
//! command). Successful I/O resumes with RAX zero. Terminal commands retire
//! the process. VERIFIED returns the recovered operation in RDX and bytes in RCX.

pub const READ: u64 = 1;
pub const WRITE: u64 = 2;
pub const FLUSH: u64 = 3;
pub const PUBLISHED: u64 = 4;
pub const RECOVERED: u64 = 5;
pub const CONFLICT: u64 = 6;
pub const VERIFIED: u64 = 7;
pub const DAMAGED: u64 = 8;

#[doc = "The bottom sector of this generation's private stack page."]
pub const BUFFER: u64 = 0x4000_0000_2000;
