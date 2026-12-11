//! XPC protocol encoding and decoding layer.

pub mod decoder;
pub mod encoder;
pub mod types;

pub use decoder::XpcDecoder;
pub use encoder::{XpcArrayValueBuilder, XpcDictValueBuilder, XpcEncoder, XpcReplyBuilder};
pub use types::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mig::PortDisposition;

    #[test]
    fn xpc_reply_builder_and_decoder_round_trip_all_wire_types() {
        let mut nested_dict_buf = [0u8; 256];
        let mut nd = XpcDictValueBuilder::new(&mut nested_dict_buf).unwrap();
        nd.put_null(b"nil").unwrap();
        nd.put_int64(b"neg", -42).unwrap();
        nd.put_uint64(b"pos", 99).unwrap();
        nd.put_double(b"pi", 3.5).unwrap();
        nd.put_date(b"ts", 1_700_000_000).unwrap();
        nd.put_bool(b"ok", true).unwrap();
        nd.put_data(b"blob", &[1, 2, 3, 4, 5]).unwrap();
        nd.put_string(b"msg", b"hello").unwrap();
        let nested_dict_len = nd.finish();

        let mut arr_buf = [0u8; 256];
        let mut ab = XpcArrayValueBuilder::new(&mut arr_buf).unwrap();
        ab.push_null().unwrap();
        ab.push_bool(false).unwrap();
        ab.push_int64(-7).unwrap();
        ab.push_uint64(123).unwrap();
        ab.push_double(2.25).unwrap();
        ab.push_string(b"item").unwrap();
        ab.push_data(b"\xaa\xbb").unwrap();
        let arr_len = ab.finish();

        let mut msg_buf = [0u8; 1024];
        let mut rb = XpcReplyBuilder::new_complex_with_ports(
            &mut msg_buf,
            0x403,
            &[
                (0x503, PortDisposition::MoveSend),
                (0x603, PortDisposition::MoveReceive),
            ],
        )
        .unwrap();
        let uuid = [0x11u8; 16];
        rb.put_null(b"k_null").unwrap();
        rb.put_bool(b"k_bool", true).unwrap();
        rb.put_int64(b"k_i64", -123456).unwrap();
        rb.put_uint64(b"k_u64", 654321).unwrap();
        rb.put_double(b"k_dbl", 1.5).unwrap();
        rb.put_date(b"k_date", 987654321).unwrap();
        rb.put_data(b"k_data", b"abc").unwrap();
        rb.put_string(b"k_str", b"harmonios").unwrap();
        rb.put_uuid(b"k_uuid", &uuid).unwrap();
        rb.put_mach_send(b"k_send").unwrap();
        rb.put_mach_recv(b"k_recv").unwrap();
        rb.put_endpoint(b"k_ep").unwrap();
        rb.put_shmem(b"k_shm", 0).unwrap();
        rb.put_empty_dict(b"k_empty_d").unwrap();
        rb.put_empty_array(b"k_empty_a").unwrap();
        rb.put_raw_value(b"k_nested", &nested_dict_buf[..nested_dict_len])
            .unwrap();
        rb.put_raw_value(b"k_arr", &arr_buf[..arr_len]).unwrap();
        let total = rb.finish().unwrap();

        // 24B header + 4B count + 2*12B port descriptors = 52B before XPC_MAGIC
        let root = XpcDecoder::parse_root(&msg_buf[52..total]).expect("valid xpc root");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"k_null")
                .unwrap()
                .xpc_type(),
            Some(XpcType::Null)
        );
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"k_bool").unwrap()),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"k_i64").unwrap()),
            Some(-123456)
        );
        assert_eq!(
            XpcDecoder::uint64(XpcDecoder::dictionary_get(root, b"k_u64").unwrap()),
            Some(654321)
        );
        assert_eq!(
            XpcDecoder::double(XpcDecoder::dictionary_get(root, b"k_dbl").unwrap()),
            Some(1.5)
        );
        assert_eq!(
            XpcDecoder::date(XpcDecoder::dictionary_get(root, b"k_date").unwrap()),
            Some(987654321)
        );
        assert_eq!(
            XpcDecoder::data(XpcDecoder::dictionary_get(root, b"k_data").unwrap()),
            Some(&b"abc"[..])
        );
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(root, b"k_str").unwrap()),
            Some("harmonios")
        );
        assert_eq!(
            XpcDecoder::uuid(XpcDecoder::dictionary_get(root, b"k_uuid").unwrap()),
            Some(uuid)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"k_ep").unwrap().xpc_type(),
            Some(XpcType::Endpoint)
        );

        let nested = XpcDecoder::dictionary_get(root, b"k_nested").unwrap();
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(nested, b"msg").unwrap()),
            Some("hello")
        );
        assert_eq!(
            XpcDecoder::data(XpcDecoder::dictionary_get(nested, b"blob").unwrap()),
            Some(&[1u8, 2, 3, 4, 5][..])
        );

        let arr = XpcDecoder::dictionary_get(root, b"k_arr").unwrap();
        assert_eq!(arr.count, 7);
        assert_eq!(
            XpcDecoder::string(XpcDecoder::array_get(arr, 5).unwrap()),
            Some("item")
        );
        assert_eq!(
            XpcDecoder::data(XpcDecoder::array_get(arr, 6).unwrap()),
            Some(&[0xaa, 0xbb][..])
        );
    }
}
