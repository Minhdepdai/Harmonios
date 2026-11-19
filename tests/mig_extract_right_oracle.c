/* Exercise Apple MIG's generated wire codec, without sending kernel messages.
 * The callback supplies deterministic values; it does not emulate Mach rights.
 */
#include "extractServer.h"
#include <assert.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

static unsigned calls;
static kern_return_t callback_result;
kern_return_t hm_oracle_mach_port_extract_right(ipc_space_t task,
    mach_port_name_t name, mach_msg_type_name_t disposition,
    mach_port_t *port, mach_msg_type_name_t *type)
{
    assert(task == 0x103 && name == 0x503);
    assert(disposition == MACH_MSG_TYPE_COPY_SEND);
    ++calls;
    *port = name;
    *type = MACH_MSG_TYPE_MOVE_SEND;
    return callback_result;
}

static void payload(const mach_msg_header_t *reply)
{
    const unsigned char *bytes = (const unsigned char *)reply;
    for (unsigned i = sizeof(*reply); i < reply->msgh_size; ++i)
        printf("%02x", bytes[i]);
}

int main(void)
{
    __Request__mach_port_extract_right_t request = {0};
    union __ReplyUnion__hm_oracle_HMPort_subsystem reply;
    request.Head.msgh_size = sizeof(request);
    request.Head.msgh_id = 3215;
    /* Server-side header after kernel receive/copyin translation. */
    request.Head.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_MOVE_SEND_ONCE, 0);
    request.Head.msgh_local_port = 0x103;
    request.Head.msgh_remote_port = 0xa03;
    request.NDR = NDR_record;
    request.name = 0x503;
    request.msgt_name = MACH_MSG_TYPE_COPY_SEND;
    memset(&reply, 0, sizeof(reply));
    assert(HMPort_server(&request.Head, (mach_msg_header_t *)&reply));
    __Reply__mach_port_extract_right_t *success = (void *)&reply;
    assert(calls == 1 && sizeof(request) == 40 && sizeof(*success) == 40);
    assert(success->Head.msgh_size == 40 && success->Head.msgh_id == 3315);
    assert(success->Head.msgh_bits & MACH_MSGH_BITS_COMPLEX);
    assert(success->msgh_body.msgh_descriptor_count == 1);
    assert(success->poly.name == 0x503 && success->poly.disposition == MACH_MSG_TYPE_MOVE_SEND);
    assert(success->poly.type == MACH_MSG_PORT_DESCRIPTOR);
    printf("{\"requestSize\":%zu,\"nameOffset\":%zu,\"dispositionOffset\":%zu,"
           "\"successSize\":%zu,\"descriptorOffset\":%zu,\"successPayloadHex\":\"",
        sizeof(request), offsetof(__Request__mach_port_extract_right_t, name),
        offsetof(__Request__mach_port_extract_right_t, msgt_name), sizeof(*success),
        offsetof(__Reply__mach_port_extract_right_t, poly));
    payload(&success->Head);
    callback_result = KERN_INVALID_RIGHT;
    memset(&reply, 0, sizeof(reply));
    assert(HMPort_server(&request.Head, (mach_msg_header_t *)&reply));
    mig_reply_error_t *error = (void *)&reply;
    assert(calls == 2 && error->RetCode == KERN_INVALID_RIGHT);
    assert(error->Head.msgh_size == 36 && !(error->Head.msgh_bits & MACH_MSGH_BITS_COMPLEX));
    printf("\",\"errorSize\":%u,\"errorPayloadHex\":\"", error->Head.msgh_size);
    payload(&error->Head);
    unsigned malformed = 0;
    for (unsigned size = 24; size <= 48; ++size) {
        if (size == sizeof(request)) continue;
        request.Head.msgh_size = size;
        memset(&reply, 0, sizeof(reply));
        assert(HMPort_server(&request.Head, (mach_msg_header_t *)&reply));
        assert(error->RetCode == MIG_BAD_ARGUMENTS && calls == 2);
        ++malformed;
    }
    request.Head.msgh_size = sizeof(request);
    request.Head.msgh_bits |= MACH_MSGH_BITS_COMPLEX;
    assert(HMPort_server(&request.Head, (mach_msg_header_t *)&reply));
    assert(error->RetCode == MIG_BAD_ARGUMENTS && calls == 2);
    request.Head.msgh_id = 3214;
    assert(!HMPort_server(&request.Head, (mach_msg_header_t *)&reply));
    assert(error->RetCode == MIG_BAD_ID && calls == 2);
    printf("\",\"rejectedSizes\":%u,\"rejectedComplex\":true,\"rejectedUnknownID\":true}\n", malformed);
}
