//! Windows Job Object：把 brain / MCP 子进程挂进一个 KILL_ON_JOB_CLOSE 的作业。
//!
//! 这样「清后台」是操作系统保证的：app 进程无论正常退出还是被杀，句柄一关闭，
//! 作业里整棵进程树（brain、MCP、以及它们再拉起的 sweep/CLI 子进程）一起结束，
//! 不依赖子进程自觉看 stdin。stdin 看门狗保留作为第二道保险。
#![cfg(windows)]

use std::os::windows::io::AsRawHandle;
use std::process::Child;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

// windows-sys 0.59 把 CreateJobObjectW 藏在额外 feature 后面；直接声明 kernel32 导出，
// 签名与 Windows SDK 一致（SECURITY_ATTRIBUTES* + PCWSTR），避免 feature 猜谜。
#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(lpjobattributes: *const core::ffi::c_void, lpname: *const u16) -> HANDLE;
}

pub struct Job(HANDLE);

// 句柄只在本进程内用；跨线程共享由外层 Mutex/Arc 保证。
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return Err("CreateJobObjectW 失败".into());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(h);
                return Err("SetInformationJobObject 失败".into());
            }
            Ok(Job(h))
        }
    }

    pub fn assign(&self, child: &Child) -> Result<(), String> {
        unsafe {
            let ok = AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE);
            if ok == 0 {
                Err("AssignProcessToJobObject 失败".into())
            } else {
                Ok(())
            }
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
