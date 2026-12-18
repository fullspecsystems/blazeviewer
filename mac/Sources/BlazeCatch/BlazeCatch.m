#import "include/BlazeCatch.h"

NSError *BlazeCatchException(void (NS_NOESCAPE ^block)(void)) {
    @try {
        block();
        return nil;
    } @catch (NSException *e) {
        NSString *reason = e.reason ?: e.name;
        return [NSError errorWithDomain:@"BlazeObjCException"
                                   code:-1
                               userInfo:@{NSLocalizedDescriptionKey : reason}];
    }
}
