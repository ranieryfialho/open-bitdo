use crate::Result;

/// Port for talking to one HID interface. Implemented by `o8-hid`,
/// and by in-memory fakes in protocol tests (replaying real captures).
pub trait Transport {
    /// Writes an output report. The first byte is the report ID (0 if unused).
    fn write(&mut self, report: &[u8]) -> Result<usize>;
    /// Reads an input report, waiting at most `timeout_ms`. Returns 0 on timeout.
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize>;
    /// Reads a feature report; `buf[0]` must hold the report ID.
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize>;
    /// Sends a feature report; `report[0]` is the report ID.
    fn send_feature(&mut self, report: &[u8]) -> Result<()>;
}
