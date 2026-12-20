use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

#[link(name = "sqlite3")]
extern "C" {
    fn sqlite3_open(filename: *const c_char, db: *mut *mut c_void) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
    fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
    fn sqlite3_exec(
        db: *mut c_void,
        sql: *const c_char,
        callback: *const c_void,
        arg: *mut c_void,
        error: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut c_void,
        index: c_int,
        value: *const c_char,
        len: c_int,
        destructor: *const c_void,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_count(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, index: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: *mut c_void, index: c_int) -> c_int;
    fn sqlite3_last_insert_rowid(db: *mut c_void) -> i64;
}

pub struct Database(*mut c_void);

// The connection is only accessed through the assistant's mutex.
unsafe impl Send for Database {}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let mut db = ptr::null_mut();
        let result = unsafe { sqlite3_open(path.as_ptr(), &mut db) };
        if result != 0 {
            let error = if db.is_null() {
                "Não foi possível abrir a memória.".into()
            } else {
                let error = unsafe { CStr::from_ptr(sqlite3_errmsg(db)) }
                    .to_string_lossy()
                    .into_owned();
                unsafe {
                    sqlite3_close(db);
                }
                error
            };
            return Err(error);
        }
        unsafe {
            sqlite3_busy_timeout(db, 3000);
        }
        Ok(Self(db))
    }

    fn error(&self) -> String {
        unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) }
            .to_string_lossy()
            .into_owned()
    }

    pub fn batch(&self, sql: &str) -> Result<(), String> {
        let sql = CString::new(sql).map_err(|e| e.to_string())?;
        if unsafe {
            sqlite3_exec(
                self.0,
                sql.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        } != 0
        {
            return Err(self.error());
        }
        Ok(())
    }

    pub fn query(&self, sql: &str, params: &[&str]) -> Result<Vec<Vec<String>>, String> {
        let sql = CString::new(sql).map_err(|e| e.to_string())?;
        let mut stmt = ptr::null_mut();
        if unsafe { sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) } != 0
        {
            return Err(self.error());
        }
        let result = (|| {
            for (index, value) in params.iter().enumerate() {
                let length = c_int::try_from(value.len()).map_err(|e| e.to_string())?;
                // SQLITE_TRANSIENT asks SQLite to copy the provided text.
                if unsafe {
                    sqlite3_bind_text(
                        stmt,
                        index as c_int + 1,
                        value.as_ptr().cast(),
                        length,
                        -1isize as *const c_void,
                    )
                } != 0
                {
                    return Err(self.error());
                }
            }
            let mut rows = Vec::new();
            loop {
                match unsafe { sqlite3_step(stmt) } {
                    100 => {
                        let count = unsafe { sqlite3_column_count(stmt) };
                        let mut row = Vec::new();
                        for index in 0..count {
                            let text = unsafe { sqlite3_column_text(stmt, index) };
                            let len = unsafe { sqlite3_column_bytes(stmt, index) };
                            row.push(if text.is_null() || len <= 0 {
                                String::new()
                            } else {
                                String::from_utf8_lossy(unsafe {
                                    std::slice::from_raw_parts(text, len as usize)
                                })
                                .into_owned()
                            });
                        }
                        rows.push(row);
                    }
                    101 => return Ok(rows),
                    _ => return Err(self.error()),
                }
            }
        })();
        unsafe {
            sqlite3_finalize(stmt);
        }
        result
    }

    pub fn last_id(&self) -> i64 {
        unsafe { sqlite3_last_insert_rowid(self.0) }
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
